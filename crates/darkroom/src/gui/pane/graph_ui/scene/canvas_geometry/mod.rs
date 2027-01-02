use std::collections::HashMap;
use std::iter;

use glam::Vec2;
use palantir::{Rect, Size, WidgetId, Window};
use scenarium::NodeId;

use crate::core::document::graph_view::GraphView;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::graph_ctx::node_shape::NodeShape;
use crate::gui::pane::graph_ui::scene::glyph::Glyph;
use crate::gui::pane::graph_ui::scene::wire::WireForm;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::PortKind;
use crate::gui::ui_action::Ui;

/// Where the nodes' glyphs stand and how large the nodes are, read off the layout of the last pass
/// by one [`Self::rebuild`] on deterministic widget ids.
///
/// Where a glyph sits is not stored: a center is its node's position in the view the caller reads
/// plus the glyph's measured offset ([`Self::center`]), so nothing has to move with a node an
/// action moved. A pass that measured it otherwise than its own layout does records again
/// ([`Self::expect`]).
///
/// **A node's rect is asked here, and a port glyph's one level down**, so every caller agrees on
/// where a node is, in world coords (cull, breaker, rubber band, view fitting). What lies under the
/// pointer is not read off a rect, which sees through what lies on top:
/// [`Drag::over`](palantir::Drag::over) says it.
#[derive(Default, Debug)]
pub(crate) struct CanvasGeometry {
    /// From its node's corner to each glyph's center. It depends on the node's content alone and not
    /// on where that stands, so it is kept across frames and tab switches: a node that was not
    /// recorded still has its ports at its place plus this, and its wires draw.
    offsets: HashMap<Glyph, Vec2>,
    /// The glyph under the pointer, or the one a held drag started from, which keeps the hover.
    hovered: Option<Glyph>,
    /// Last measured body size per node, from the pre-transform, unclipped `layout_rect`, kept
    /// across frames like the offsets: a culled node records no response, yet view-fitting
    /// and the rubber band must see off-screen nodes. An entry whose node an edit reshaped while it
    /// was culled goes, so the node is measured again as a new one is. Refused: recording every
    /// culled node after an edit, a frame that draws the whole graph. Read through
    /// [`Self::node_world_rect`].
    ///
    /// Only the size is cached, never the position, which the document has.
    measured: HashMap<NodeId, Measured>,
    has_unmeasured: bool,
}

/// A node's body as it was last laid out.
#[derive(Clone, Copy, Debug)]
struct Measured {
    size: Size,
    /// What it was laid out from; `None` where an edit landed before it was read, so the size is
    /// good for paint and matches no shape.
    of: Option<MeasuredOf>,
}

/// The definitions a node was last measured under, and its shape there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MeasuredOf {
    definitions: u64,
    shape: NodeShape,
}

/// How far, in logical px, a glyph may stand from where a pass took it to be with nothing to record
/// again: its offset is a difference of two places on the canvas, which an `f32` holds to 1/128 px
/// at 100,000 px, so a glyph that moves with its node rounds apart by that much. A 32nd of a pixel
/// does not show.
const PLACE_SLACK: f32 = 1.0 / 32.0;

/// Where a pass took the center of `widget` to stand, from the corner of `within`; `None` where it
/// did not know.
#[derive(Clone, Copy, Debug)]
struct TakenPlace {
    widget: WidgetId,
    within: WidgetId,
    center: Option<Vec2>,
}

impl TakenPlace {
    /// A widget the layout does not hold stands nowhere else. [`CanvasGeometry::rebuild`] takes each
    /// place the last layout holds, so a pass starts from `true` and a layout that moves one turns it.
    fn holds(&self, window: &Window) -> bool {
        let rects = window
            .layout_rect(self.widget)
            .zip(window.layout_rect(self.within));
        rects.is_none_or(|(widget, within)| {
            let now = widget.center() - within.min;
            self.center
                .is_some_and(|taken| (now - taken).abs().max_element() <= PLACE_SLACK)
        })
    }
}

impl CanvasGeometry {
    pub(crate) const fn has_unmeasured(&self) -> bool {
        self.has_unmeasured
    }

    /// The world-space (inner-canvas pre-transform) body rect of the node placed at `pos`: that and
    /// the cached size, so a node the document moved under a live gesture culls and hits where it is
    /// today. `None` until the node's first record. By id and place, not a resolved node: the cull
    /// asks for every node and drops most.
    pub(crate) fn node_world_rect(&self, node_id: NodeId, pos: Vec2) -> Option<Rect> {
        let size = self.measured.get(&node_id)?.size;
        Some(Rect { min: pos, size })
    }

    /// Drops every cross-frame entry whose node `keep` rejects.
    ///
    /// `offsets` and `measured` deliberately outlive the scene, as a graph whose tab is merely
    /// closed must still resolve its port centers the frame it comes back; deletion is the reason
    /// to evict, since a `NodeId` is never reused. Run beside the preview store's reconcile when
    /// the node set changed.
    pub(crate) fn retain_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.offsets.retain(|glyph, _| keep(glyph.node()));
        self.measured.retain(|id, _| keep(*id));
    }

    /// One walk over every node, and over the glyphs of each that recorded; the body's rect is the
    /// node's cached size. `laid_out` is the definition revision the rects in `ui` were recorded
    /// from.
    pub(crate) fn rebuild(&mut self, ui: &Ui, graph_ctx: GraphCtx<'_>, laid_out: Option<u64>) {
        self.hovered = None;
        self.has_unmeasured = false;
        let graph = graph_ctx.graph();
        let cur = graph_ctx.open().definition_revision();
        for (&node_id, placement) in &graph_ctx.view().node_placements {
            let resolve = || NodeCtx::resolve(graph_ctx, node_id, placement.pos);
            // A node that didn't record has no glyph that did either: nothing to measure, and
            // nothing of it interacts. A culled node costs two lookups, not one per glyph, and is
            // resolved once per edit of a definition.
            let Some(rect) = ui.layout_rect(wid::body(graph, node_id)) else {
                self.keep_unchanged(node_id, cur, resolve);
                continue;
            };
            let n = resolve();
            let before = self.measured.get(&node_id).and_then(|held| held.of);
            let of = before
                .filter(|of| laid_out == Some(of.definitions))
                .or_else(|| {
                    (laid_out == Some(cur)).then(|| MeasuredOf {
                        definitions: cur,
                        shape: NodeShape::of(n),
                    })
                });
            let size = rect.size;
            self.measured.insert(node_id, Measured { size, of });
            for glyph in glyphs(n) {
                let shown = ui.response_for(glyph.wid(graph));
                if let Some(at) = shown.layout_rect {
                    self.offsets.insert(glyph, at.center() - rect.min);
                }
                if shown.is_hovered() {
                    self.hovered = Some(glyph);
                }
            }
        }
    }

    /// Say where this pass took `node`, which it recorded, and its glyphs to stand, so that a layout
    /// which puts one elsewhere records again: its wires are on its ports in the frame it changes.
    pub(crate) fn expect(&self, ui: &mut Ui, node: NodeCtx<'_>) {
        let graph = node.graph_ctx.graph();
        let body = wid::body(graph, node.node_id);
        let size = self.measured.get(&node.node_id).map(|held| held.size);
        let size = size.map(|size| Vec2::from(size) * 0.5);
        let offsets =
            glyphs(node).map(|glyph| (glyph.wid(graph), self.offsets.get(&glyph).copied()));
        for (widget, center) in iter::once((body, size)).chain(offsets) {
            let taken = TakenPlace {
                widget,
                within: body,
                center,
            };
            ui.tracked(taken, TakenPlace::holds);
        }
    }

    /// Hold the size of `node_id`, which did not record, to the definitions `cur`: it goes where
    /// the node `resolve` gives has another shape than the one measured.
    fn keep_unchanged<'a>(
        &mut self,
        node_id: NodeId,
        cur: u64,
        resolve: impl FnOnce() -> NodeCtx<'a>,
    ) {
        let kept = self.measured.get_mut(&node_id).is_some_and(|held| {
            let Some(of) = &mut held.of else {
                return false;
            };
            if of.definitions != cur {
                if of.shape != NodeShape::of(resolve()) {
                    return false;
                }
                of.definitions = cur;
            }
            true
        });
        if !kept {
            self.measured.remove(&node_id);
            self.has_unmeasured = true;
        }
    }

    /// The glyph's center in canvas-local pre-transform coords, its node placed as `view` has it:
    /// for a node off screen too, so a wire leaving the viewport stays anchored to the port it runs
    /// to. `None` when the glyph hasn't measured yet or `view` does not place its node. An offset
    /// outlives its port's declaration, so the caller asks only for a port the node shows.
    pub(crate) fn center(&self, view: &GraphView, glyph: impl Into<Glyph>) -> Option<Vec2> {
        let glyph = glyph.into();
        let offset = self.offsets.get(&glyph)?;
        Some(view.node_placements.get(&glyph.node())?.pos + *offset)
    }

    /// Where a wire of `form` ends at `end`: on its glyph, or on its ghost where its node does not
    /// declare it. A committed wire joins two declared ports, so its ends are live. A ghost wire's end
    /// is asked, as an offset outlives its port's declaration: that the live glyph has one says
    /// nothing.
    pub(crate) fn wire_end(
        &self,
        graph_ctx: GraphCtx<'_>,
        end: impl Into<Glyph>,
        form: WireForm,
    ) -> Option<Vec2> {
        let end = end.into();
        let is_live = match form {
            WireForm::Live => true,
            WireForm::Ghost => end.is_declared(graph_ctx),
        };
        self.center(graph_ctx.view(), if is_live { end } else { end.ghost() })
    }

    pub(crate) fn is_hovered(&self, glyph: Glyph) -> bool {
        self.hovered == Some(glyph)
    }
}

/// Every glyph `node` shows.
fn glyphs(node: NodeCtx<'_>) -> impl Iterator<Item = Glyph> {
    let ports = [PortKind::Input, PortKind::Output];
    let ports = ports.into_iter().flat_map(move |kind| node.ports(kind));
    let ghosts = node.ghost_inputs().chain(node.ghost_outputs());
    ports
        .map(Glyph::Port)
        .chain(node.event_ports().map(Glyph::Event))
        .chain(node.trigger_ports().map(Glyph::Trigger))
        .chain(ghosts.map(|ghost| Glyph::GhostPort(ghost.port)))
        .chain(
            node.ghost_events()
                .map(|ghost| Glyph::GhostEvent(ghost.event)),
        )
        .chain(node.ghost_trigger_ports().map(Glyph::GhostTrigger))
}

#[cfg(test)]
pub(crate) mod test_internals {
    use super::*;

    impl CanvasGeometry {
        pub(crate) fn seed_node_size(&mut self, id: NodeId, size: Size) {
            self.measured.insert(id, Measured { size, of: None });
        }

        pub(crate) fn caches_node(&self, id: NodeId) -> bool {
            self.measured.contains_key(&id)
        }
    }
}

#[cfg(test)]
mod tests;
