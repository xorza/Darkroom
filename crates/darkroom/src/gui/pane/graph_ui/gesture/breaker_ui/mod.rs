use crate::gui::ui_action::Ui;
use palantir::{LineCap, LineJoin, Shape, Stroke};

use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::button_stroke::{ButtonStroke, StrokeStep};
use crate::gui::pane::graph_ui::probe::breaker_probe::BreakerProbe;
use crate::gui::pane::graph_ui::probe::scribble::Scribble;

/// Owns the active wire-breaker gesture (RMB / Ctrl+LMB drag on the outer canvas) and hands the
/// canvas record a `BreakerProbe` so draws can flag intersections inline.
///
/// The stroke holds the gesture and is cancelled by one reset; the buffers it fills stay put and
/// are reclaimed by the next scribble, as the tie line's do.
#[derive(Default, Debug)]
pub(crate) struct BreakerUi {
    /// The stroke in flight, the whole of the gesture's identity; [`Self::scribble`]'s contents
    /// are meaningless while it is idle.
    stroke: ButtonStroke,
    scribble: Scribble,
}

impl BreakerUi {
    /// Drops the in-flight scribble. Only the latch is cleared; the buffers keep their capacity.
    pub(crate) const fn reset(&mut self) {
        self.stroke.reset();
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.stroke.in_flight()
    }

    /// Drives the gesture from the outer canvas response: start, extend, release. On release,
    /// drains the two `broken_*` collections into their severing `GraphIntent`s (`RemoveNode`,
    /// `SetInput { to: None }`, `SetSubscription { to: false }`). `RemoveNode` supersedes any
    /// per-edge severing on the same target, as its undo step already detaches every incoming edge
    /// and pin. The context's Esc drops the scribble without emitting.
    pub(crate) fn input(
        &mut self,
        ui: &Ui,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
        latching: Option<CanvasGesture>,
    ) {
        let ctx = stage.ctx;
        // The classifier hands back the latching button, which the stroke polls for continuation.
        let latch = match latching {
            Some(CanvasGesture::Breaker(button)) => Some(button),
            _ => None,
        };
        let zoom = ctx.graph_ctx().camera().zoom;
        match self.stroke.step(ui, ctx, latch) {
            StrokeStep::Started { from, at } => {
                self.scribble.restart(from);
                self.scribble.add_point(at, zoom);
            }
            StrokeStep::Moved(at) => self.scribble.add_point(at, zoom),
            StrokeStep::Released => {
                release(&mut self.scribble, ctx.graph_ctx(), stage.out);
            }
            StrokeStep::Idle => {}
        }
    }

    /// Hands the active state to the node body and both wire hit-tests, or an inert probe when no
    /// scribble is in flight. Called once per record pass, so `begin_frame` clears last pass's
    /// marks exactly once.
    pub(crate) fn probe(&mut self) -> BreakerProbe<'_> {
        if !self.stroke.in_flight() {
            return BreakerProbe::new(None);
        }
        self.scribble.begin_frame();
        BreakerProbe::new(Some(&mut self.scribble))
    }

    /// Paints the polyline; a no-op when no gesture is active or it has fewer than 2 samples.
    pub(crate) fn record(&self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (theme, zoom) = (ctx.theme(), ctx.zoom());
        if !self.stroke.in_flight() || self.scribble.points.len() < 2 {
            return;
        }
        ui.add_shape(
            Shape::polyline(&self.scribble.points),
            Stroke::new(theme.canvas.breaker_stroke, theme.canvas.wire_at(zoom))
                .with_cap(LineCap::Round)
                .with_join(LineJoin::Round),
        );
    }
}

/// A released scribble: drains each target set into its severing intent. Drained rather than
/// moved out, as moving would hand the allocation to the intent instead of the next gesture.
///
/// A wire the last record drew may be gone by now, as an undo ahead of the release puts back what
/// its input held before, which is not what the stroke crossed: only one the graph still holds is
/// cut. One a removed node takes with it is not cut again, to avoid redundant history.
fn release(scribble: &mut Scribble, graph_ctx: GraphCtx<'_>, out: &mut Requests) {
    let Scribble {
        broken,
        broken_node_ids,
        ..
    } = scribble;
    let (graph, body) = (graph_ctx.graph(), graph_ctx.body());
    out.extend_graph(
        graph,
        broken_node_ids
            .iter()
            .map(|&node_id| GraphIntent::RemoveNode { node_id }),
    );
    for wire in broken.drain(..).filter(|wire| wire.is_held_by(body)) {
        let cut = match wire {
            WireKey::Data(DataWire { input, .. }) if !broken_node_ids.contains(&input.node_id) => {
                GraphIntent::set_input(input, None)
            }
            WireKey::Event(subscription)
                if !wire
                    .ends()
                    .iter()
                    .any(|node_id| broken_node_ids.contains(node_id)) =>
            {
                GraphIntent::SetSubscription {
                    subscription,
                    to: false,
                }
            }
            WireKey::Data(_) | WireKey::Event(_) => continue,
        };
        out.push_graph(graph, cut);
    }
    broken_node_ids.clear();
}

#[cfg(test)]
mod tests;
