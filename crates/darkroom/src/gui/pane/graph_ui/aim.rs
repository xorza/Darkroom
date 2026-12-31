//! [`Aim`]: where a command acts on a graph pane.

use glam::Vec2;

use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;

/// Where a command that names no place acts on a graph pane.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Aim {
    /// In the window's logical pixels.
    pub(crate) window: Vec2,
    pub(crate) world: Vec2,
}

impl Aim {
    /// `at`, a place in the window, or the pane's center when that is outside it or there is none, as
    /// of a pick from the menu bar.
    pub(crate) fn of(ctx: CanvasCtx<'_>, at: Option<Vec2>) -> Self {
        let (min, size) = (ctx.pane().min, ctx.pane_size());
        let inside = |at: &Vec2| at.cmpge(min).all() && at.cmple(min + size).all();
        let window = at.filter(inside).unwrap_or(min + size * 0.5);
        Self {
            window,
            world: ctx.world(window),
        }
    }
}
