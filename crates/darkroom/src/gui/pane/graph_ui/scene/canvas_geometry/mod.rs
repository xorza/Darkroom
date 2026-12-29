use std::collections::HashMap;
use std::fmt::Debug;

use glam::Vec2;
use palantir::{Rect, Size, WidgetId};
use scenarium::{EventPort, GraphId, NodeId, Subscription, TriggerPort};

use crate::core::document::wire_key::{DataWire, WireKey};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::graph_ctx::node_shape::NodeShape;
use crate::gui::node_key::NodeKey;
use crate::gui::pane::graph_ui::scene::canvas_geometry::port_layer::PortLayer;
use crate::gui::pane::graph_ui::scene::wire::WireForm;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::{PortKind, PortRef};
use crate::gui::ui_action::Ui;

pub(crate) mod port_layer;

/// Where the nodes' glyphs stand and how large the nodes are, read off the layout of the last pass
/// by one [`Self::rebuild`] on deterministic widget ids.
///
/// Where a glyph sits is not stored: a center is its node's position in the view the caller reads
/// plus the glyph's measured offset ([`PortLayer::center`]), so nothing has to move with a node an
/// action moved. A pass that measured it otherwise than its own layout does records again
/// ([`Self::expect`]).
///
/// **A node's rect is asked here, and a port glyph's one level down**, so every caller agrees on
/// where a node is, in world coords (cull, breaker, rubber band, view fitting). What lies under the
/// pointer is not read off a rect, which sees through what lies on top:
/// [`Drag::over`](palantir::Drag::over) says it.
#[derive(Default, Debug)]
pub(crate) struct CanvasGeometry {
    pub(crate) ports: PortLayer<PortRef>,
    /// Event glyphs (the white triangles under a node's outputs), keyed by [`EventPort`].
    pub(crate) events: PortLayer<EventPort>,
    /// Trigger glyphs, keyed by [`TriggerPort`]: a node's own, the arrow on the header of a sink
    /// and of an instance with a trigger, and the `Outputs` node's rows.
    pub(crate) triggers: PortLayer<TriggerPort>,
    /// Ghost ports' hollow dots, where a ghost wire ends.
    pub(crate) ghost_ports: PortLayer<PortRef>,
    /// Ghost events' glyphs; [`Self::ghost_ports`] for a ghost subscription's emitter end.
    pub(crate) ghost_events: PortLayer<EventPort>,
    /// Ghost triggers, a node's own on its header and an `Outputs` node's rows;
    /// [`Self::ghost_ports`] for a ghost subscription's subscriber end.
    pub(crate) ghost_triggers: PortLayer<TriggerPort>,
    /// Last measured body size per node, from the pre-transform, unclipped `layout_rect`, kept
    /// across frames like `PortLayer::offsets`: a culled node records no response, yet view-fitting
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
        self.ports.retain_nodes(&keep);
        self.events.retain_nodes(&keep);
        self.triggers.retain_nodes(&keep);
        self.ghost_ports.retain_nodes(&keep);
        self.ghost_events.retain_nodes(&keep);
        self.ghost_triggers.retain_nodes(&keep);
        self.measured.retain(|id, _| keep(*id));
    }

    /// One walk over every node, and over the glyphs of each that recorded; the body's rect is the
    /// node's cached size. `laid_out` is the definition revision the rects in `ui` were recorded
    /// from.
    pub(crate) fn rebuild(&mut self, ui: &Ui, graph_ctx: GraphCtx<'_>, laid_out: Option<u64>) {
        self.ports.begin_pass();
        self.events.begin_pass();
        self.triggers.begin_pass();
        self.ghost_ports.begin_pass();
        self.ghost_events.begin_pass();
        self.ghost_triggers.begin_pass();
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
                    self.measure(glyph, at.center() - rect.min);
                }
                if shown.is_hovered() {
                    self.hover(glyph);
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
        ui.expect_center(body, body, size.map(|size| Vec2::from(size) * 0.5));
        for glyph in glyphs(node) {
            ui.expect_center(glyph.wid(graph), body, self.offset(glyph));
        }
    }

    fn measure(&mut self, glyph: Glyph, offset: Vec2) {
        match glyph {
            Glyph::Port(port) => self.ports.measure(port, offset),
            Glyph::Event(event) => self.events.measure(event, offset),
            Glyph::Trigger(trigger) => self.triggers.measure(trigger, offset),
            Glyph::GhostPort(port) => self.ghost_ports.measure(port, offset),
            Glyph::GhostEvent(event) => self.ghost_events.measure(event, offset),
            Glyph::GhostTrigger(trigger) => self.ghost_triggers.measure(trigger, offset),
        }
    }

    const fn hover(&mut self, glyph: Glyph) {
        match glyph {
            Glyph::Port(port) => self.ports.hover(port),
            Glyph::Event(event) => self.events.hover(event),
            Glyph::Trigger(trigger) => self.triggers.hover(trigger),
            Glyph::GhostPort(port) => self.ghost_ports.hover(port),
            Glyph::GhostEvent(event) => self.ghost_events.hover(event),
            Glyph::GhostTrigger(trigger) => self.ghost_triggers.hover(trigger),
        }
    }

    fn offset(&self, glyph: Glyph) -> Option<Vec2> {
        match glyph {
            Glyph::Port(port) => self.ports.offset(port),
            Glyph::Event(event) => self.events.offset(event),
            Glyph::Trigger(trigger) => self.triggers.offset(trigger),
            Glyph::GhostPort(port) => self.ghost_ports.offset(port),
            Glyph::GhostEvent(event) => self.ghost_events.offset(event),
            Glyph::GhostTrigger(trigger) => self.ghost_triggers.offset(trigger),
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

    /// Where a wire of `form` ends on the data port `port`: its circle's center, or its ghost dot's
    /// for a port its node does not declare.
    pub(crate) fn port_center(
        &self,
        graph_ctx: GraphCtx<'_>,
        port: PortRef,
        form: WireForm,
    ) -> Option<Vec2> {
        let layers = [&self.ports, &self.ghost_ports];
        end_center(layers, graph_ctx, port, form, |node| match port.kind {
            PortKind::Input => node.input(port.port).is_some(),
            PortKind::Output => node.output(port.port).is_some(),
        })
    }

    /// [`Self::port_center`] for an event wire's emitter end.
    pub(crate) fn event_center(
        &self,
        graph_ctx: GraphCtx<'_>,
        event: EventPort,
        form: WireForm,
    ) -> Option<Vec2> {
        let layers = [&self.events, &self.ghost_events];
        end_center(layers, graph_ctx, event, form, |node| {
            node.event(event.event).is_some()
        })
    }

    /// [`Self::port_center`] for an event wire's trigger end.
    pub(crate) fn trigger_center(
        &self,
        graph_ctx: GraphCtx<'_>,
        trigger: TriggerPort,
        form: WireForm,
    ) -> Option<Vec2> {
        let layers = [&self.triggers, &self.ghost_triggers];
        end_center(layers, graph_ctx, trigger, form, |node| {
            node.has_trigger(trigger.trigger)
        })
    }

    /// Whether the glyph at either end of `wire` is hovered. A port shows in one layer a frame, the
    /// live or the ghost one, so both are asked.
    pub(crate) fn wire_end_hovered(&self, wire: WireKey) -> bool {
        match wire {
            WireKey::Data(DataWire { output, input }) => {
                [PortRef::from(output), PortRef::from(input)]
                    .into_iter()
                    .any(|port| self.ports.is_hovered(port) || self.ghost_ports.is_hovered(port))
            }
            WireKey::Event(Subscription { event, trigger }) => {
                self.events.is_hovered(event)
                    || self.ghost_events.is_hovered(event)
                    || self.triggers.is_hovered(trigger)
                    || self.ghost_triggers.is_hovered(trigger)
            }
        }
    }
}

/// A glyph of a node that a wire ends on, by the layer that holds it.
#[derive(Clone, Copy, Debug)]
enum Glyph {
    Port(PortRef),
    Event(EventPort),
    Trigger(TriggerPort),
    GhostPort(PortRef),
    GhostEvent(EventPort),
    GhostTrigger(TriggerPort),
}

impl Glyph {
    fn wid(self, graph: GraphId) -> WidgetId {
        match self {
            Self::Port(port) => wid::port_circle(graph, port),
            Self::Event(event) => wid::event_glyph(graph, event),
            Self::Trigger(trigger) => wid::trigger_glyph(graph, trigger),
            Self::GhostPort(port) => wid::ghost_port(graph, port),
            Self::GhostEvent(event) => wid::ghost_event(graph, event),
            Self::GhostTrigger(trigger) => wid::ghost_trigger_glyph(graph, trigger),
        }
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

/// The center of `key` in the layer its wire ends in, of `[live, ghost]`. A committed wire joins
/// two declared ports, so its ends are live. A ghost's end is live where its node still `declares`
/// the port, which is asked: an offset outlives its port's declaration, so finding one in the live
/// layer says nothing.
fn end_center<K: NodeKey>(
    [live, ghost]: [&PortLayer<K>; 2],
    graph_ctx: GraphCtx<'_>,
    key: K,
    form: WireForm,
    declares: impl FnOnce(NodeCtx<'_>) -> bool,
) -> Option<Vec2> {
    let is_live = match form {
        WireForm::Live => true,
        WireForm::Ghost => graph_ctx.node(key.node()).is_some_and(declares),
    };
    let layer = if is_live { live } else { ghost };
    layer.center(graph_ctx.view(), key)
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
