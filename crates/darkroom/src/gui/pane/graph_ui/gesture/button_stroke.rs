//! [`ButtonStroke`]: a stroke across the bare canvas, held by the button that latched it.

use glam::Vec2;
use palantir::{PointerButton, Ui};

use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;

/// A stroke across the bare canvas (the breaker's scribble, the tie line) held by the button whose
/// drag latched it, which the release check polls: a Ctrl+LMB stroke keeps reading Left.
#[derive(Debug, Default)]
pub(crate) struct ButtonStroke {
    latched: Option<PointerButton>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StrokeStep {
    /// Nothing this frame: no stroke, an Esc dropped it, or the pointer is off the surface.
    Idle,
    /// The drag latched: the press went down on `from`, and the pointer is at `at`.
    Started {
        from: Vec2,
        at: Vec2,
    },
    Moved(Vec2),
    /// The button let go; the owner acts on what the stroke crossed.
    Released,
}

impl ButtonStroke {
    pub(crate) const fn reset(&mut self) {
        self.latched = None;
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.latched.is_some()
    }

    /// Steps the stroke one frame off the outer canvas: latches when idle and `latch` names the
    /// button the canvas classified, follows the pointer while it drags, and ends on its release.
    /// The context's Esc drops it.
    pub(crate) fn step(
        &mut self,
        ui: &Ui,
        ctx: CanvasCtx<'_>,
        latch: Option<PointerButton>,
    ) -> StrokeStep {
        let resp = ui.response_for(canvas::outer_wid(ctx.graph_ctx().graph()));
        let viewport = ctx.graph_ctx().camera();
        if ctx.cancelled() {
            self.latched = None;
            return StrokeStep::Idle;
        }
        if self.latched.is_none()
            && let Some(button) = latch
            && let (Some(local), Some(travel)) =
                (resp.pointer_local, resp.button(button).drag.delta())
        {
            self.latched = Some(button);
            return StrokeStep::Started {
                from: viewport.to_world(local - travel),
                at: viewport.to_world(local),
            };
        }
        let Some(button) = self.latched else {
            return StrokeStep::Idle;
        };
        if resp.button(button).drag.delta().is_some() {
            return resp.pointer_local.map_or(StrokeStep::Idle, |local| {
                StrokeStep::Moved(viewport.to_world(local))
            });
        }
        self.latched = None;
        StrokeStep::Released
    }
}
