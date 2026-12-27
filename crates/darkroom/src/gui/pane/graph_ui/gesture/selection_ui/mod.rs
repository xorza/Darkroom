use std::collections::BTreeSet;

use crate::gui::ui_action::Ui;
use glam::Vec2;
use palantir::{Border, DragState, Modifiers, Paint, Rect, Shape};

use crate::core::document::item_id::ItemId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::stage::Stage;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::theme::Theme;

/// Rubber-band multi-selection. A plain left-drag on empty canvas sweeps a rectangle; the nodes it
/// intersects and the ties whose centers it holds highlight live and are committed on release.
/// Shift at drag-start extends the current selection instead of replacing it. Ctrl+LMB and RMB
/// are the breaker's, so this claims only unmodified left-drags that reach the bare canvas.
#[derive(Default, Debug)]
pub(crate) struct SelectionUi {
    band: Option<RubberBand>,
    /// The swept set while a band is active, sorted and deduplicated so
    /// [`Selection::contains`](crate::gui::pane::graph_ui::selection::Selection::contains) can
    /// binary-search it. Owned here rather than written into the document, which the gesture
    /// touches once, on release.
    ///
    /// Refilled every frame of the drag, so a `Vec`'s `clear` keeps the allocation where a
    /// `BTreeSet` would rebuild its tree. [`Self::preview`] says whether the contents mean
    /// anything.
    swept: Vec<ItemId>,
}

#[derive(Clone, Debug)]
struct RubberBand {
    /// Anchor and live corner in inner-canvas pre-transform (world) coords, the frame node
    /// positions live in. `cur` is refreshed from the pointer every frame.
    start: Vec2,
    cur: Vec2,
    /// Pre-drag selection captured at latch (empty unless Shift extends). The swept set unions
    /// onto this each frame, so the additive base is fixed at latch. Inside the band, as it is
    /// meaningless without one.
    base: BTreeSet<ItemId>,
}

impl RubberBand {
    fn rect(&self) -> Rect {
        Rect::from_min_max(self.start.min(self.cur), self.start.max(self.cur))
    }
}

impl SelectionUi {
    /// Drops the in-flight band; `swept` is cleared in place, keeping its allocation.
    pub(crate) fn reset(&mut self) {
        self.band = None;
        self.swept.clear();
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.band.is_some()
    }

    /// The live swept set while a band is in flight, for node draw to paint against; `None` when
    /// none is active.
    pub(crate) fn preview(&self) -> Option<&[ItemId]> {
        self.band.is_some().then_some(&self.swept)
    }

    /// Drives the gesture from the outer-canvas response: latches on an unmodified left-drag-start,
    /// tracks the live corner, and recomputes the swept set every frame (read back via
    /// [`Self::preview`]). `Document`/undo are touched once, by the committing `SetSelection` on
    /// release. The context's Esc and a drag cut off drop the band without emitting.
    pub(crate) fn input(
        &mut self,
        ui: &mut Ui,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
        latching: Option<CanvasGesture>,
    ) {
        let ctx = stage.ctx;
        let graph_ctx = ctx.graph_ctx();
        let resp = ui.response_for(canvas::outer_wid(stage.ctx.graph_ctx().graph()));
        if self.band.is_none()
            && latching == Some(CanvasGesture::Select)
            && let Some(p) = resp.pointer_local
            && let Some(travel) = resp.left.drag.delta()
        {
            // The band opens where the press went down, not where the drag latched past its
            // threshold.
            let viewport = graph_ctx.camera();
            let band = RubberBand {
                start: viewport.to_world(p - travel),
                cur: viewport.to_world(p),
                // Shift is a gesture parameter (extend vs replace), not arbitration, so it is read
                // here, not in the classifier. Captured once.
                base: if ui.modifiers().contains(Modifiers::SHIFT) {
                    graph_ctx.selected().clone()
                } else {
                    BTreeSet::new()
                },
            };
            self.band = Some(band);
        }
        if ctx.cancelled() {
            self.band = None;
        }
        let Some(mut band) = self.band.take() else {
            return;
        };
        if let Some(p) = resp.pointer_local {
            band.cur = graph_ctx.camera().to_world(p);
        }
        let rect = band.rect();
        let swept = &mut self.swept;
        swept.clear();
        swept.extend(band.base.iter().copied());
        for n in graph_ctx.nodes() {
            // The cached-size world rect, so nodes the viewport cull skipped still sweep.
            // Never-measured nodes (first frame) can't be hit yet.
            let Some(body) = ctx.geometry().node_world_rect(n.node_id, n.pos) else {
                continue;
            };
            if rect.intersects(body) {
                swept.push(ItemId::Node(n.node_id));
            }
        }
        swept.extend(
            graph_ctx
                .view()
                .ties
                .iter()
                .filter(|(_, placed)| rect.contains(placed.pos))
                .map(|(&tie, _)| ItemId::Tie(tie)),
        );
        // The sweep appends in paint order and can re-add a node the base already held, so both
        // properties `Selection::Swept` promises are restored here.
        swept.sort_unstable();
        swept.dedup();
        // Only the release commits, and only its frame pays for the owned set the intent carries.
        match resp.left.drag {
            DragState::Started { .. } | DragState::Active { .. } => {
                self.band = Some(band);
                return;
            }
            DragState::Cut | DragState::None => return,
            DragState::Stopped => {}
        }
        stage.out.push_graph(
            stage.ctx.graph_ctx().graph(),
            GraphIntent::SetSelection {
                to: swept.iter().copied().collect(),
            },
        );
    }

    /// Paints the in-progress rectangle inside the inner canvas, so its world coords ride the
    /// nodes' pan/zoom transform. No-op when no gesture is active or the rect has no area yet.
    ///
    /// The border is a hairline on screen at every `zoom`: palantir scales a stroke by the
    /// canvas's transform, so its world width is the hairline over the zoom.
    pub(crate) fn record(&self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (theme, zoom) = (ctx.theme(), ctx.zoom());
        let Some(band) = self.band.as_ref() else {
            return;
        };
        let rect = band.rect();
        if rect.area() <= f32::EPSILON {
            return;
        }
        ui.add_shape(
            Shape::rect().at(rect),
            Paint::from(theme.colors.selection_fill()).with_border(border(theme, zoom)),
        );
    }
}

fn border(theme: &Theme, zoom: f32) -> Border {
    Border::new(
        theme.colors.selection_border(),
        theme.stroke.hairline / zoom,
    )
}

#[cfg(test)]
mod tests;
