//! The canvas camera's held input.

use common::FloatExt;
use glam::Vec2;

use palantir::Ui;

use crate::core::document::viewport::Viewport;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::stage::Stage;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::pane::graph_ui::gesture::pan_zoom;
use crate::gui::pane::graph_ui::unsettled_ctx::UnsettledCtx;
use crate::gui::widgets::pan_drag;
use crate::gui::widgets::zoom_range::ScrollFrame;

/// The camera's held input: a middle-button pan, from its press to its release. Wheel, touchpad
/// and pinch input has no press to hold. The camera is outside the undo history, so a pan is no
/// undo gesture: `crates/darkroom/AGENTS.md`, "Undo", "The camera is outside the undo history".
#[derive(Debug, Default)]
pub(crate) struct CameraGesture {
    pan: Option<Vec2>,
}

impl CameraGesture {
    pub(crate) const fn reset(&mut self) {
        self.pan = None;
    }

    /// Whether a pan drag is latched; scroll input never counts.
    pub(crate) const fn in_flight(&self) -> bool {
        self.pan.is_some()
    }

    /// Reads the outer canvas's response, computes the target viewport, emits a
    /// `GraphIntent::SetViewport` when it changed, the only thing that moves the document's
    /// camera, and returns the stored camera the frame leaves. Three sources, which add up in one
    /// frame:
    ///
    /// - **Middle-button drag** (`Sense::DRAG` + `Ui::drag_delta_by`): pan, `anchor + delta` from
    ///   the latch until release. Left-drag stays with rubber-band selection.
    /// - **Scroll** (`Sense::SCROLL`): a wheel or a touchpad swipe pans, and either zooms about
    ///   the cursor under the command key (`crates/darkroom/AGENTS.md`, "One scroll rule").
    ///   Palantir ingests the scroll delta already negated, so `+y` means "scroll content down" →
    ///   zoom out, and `-y` (wheel up) → zoom in.
    /// - **Pinch** (`Sense::PINCH`): zoom about the cursor, with the `Response::pointer_local`
    ///   pivot.
    pub(crate) fn input(&mut self, ui: &Ui, stage: &mut Stage<'_, UnsettledCtx<'_>>) -> Viewport {
        let ctx = stage.ctx;
        // The stored camera, not the landed one the canvas draws: the input folds onto the exact
        // pan, so a zoom keeps its pivot under the pointer.
        let viewport = ctx.graph_ctx().view().viewport;
        if ctx.cancelled()
            && let Some(back) = self.cancel_pan(viewport)
        {
            stage.out.push_graph(
                ctx.graph_ctx().graph(),
                GraphIntent::SetViewport { to: back },
            );
            return back;
        }
        let resp = ui.response_for(canvas::outer_wid(stage.ctx.graph_ctx().graph()));
        let mut v = viewport;
        // The pan latch comes from the central classification; continuation, scroll and pinch read
        // the response directly.
        if ctx.input().gesture == Some(CanvasGesture::Pan) {
            self.pan = Some(viewport.pan);
        }
        let scroll = |v: &mut Viewport| {
            pan_zoom::CANVAS_ZOOM.fold_scroll(v, ScrollFrame::of(ui, &resp));
        };
        if let (Some(anchor), Some(delta)) = (&mut self.pan, resp.middle.drag.delta()) {
            pan_drag::fold(anchor, delta, &mut v, scroll);
        } else {
            self.pan = None;
            scroll(&mut v);
        }
        // Exact float `!=` would emit on the last-bit noise the zoom-about-cursor algebra leaves;
        // `approximately_eq` reads at the pan's own magnitude rather than a fixed epsilon a
        // four-digit pan would swamp.
        let unchanged =
            v.pan.approximately_eq(viewport.pan) && v.zoom.approximately_eq(viewport.zoom);
        if unchanged {
            return viewport;
        }
        stage
            .out
            .push_graph(ctx.graph_ctx().graph(), GraphIntent::SetViewport { to: v });
        v
    }

    /// Drops the pan drag in flight and takes back its travel from `viewport`, as Esc does, keeping
    /// what was scrolled and zoomed meanwhile; `None` with no pan in flight.
    fn cancel_pan(&mut self, viewport: Viewport) -> Option<Viewport> {
        let start = self.pan.take()?;
        Some(Viewport {
            pan: start,
            ..viewport
        })
    }
}

#[cfg(test)]
mod tests;
