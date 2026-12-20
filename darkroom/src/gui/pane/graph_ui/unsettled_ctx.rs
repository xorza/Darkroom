//! The canvas's context before its geometry settles.

use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasInput;

/// The graph canvas and this frame's input before geometry settles.
///
/// Between [`GraphCtx`] and [`CanvasCtx`](crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx),
/// which adds geometry. Pan/zoom, group drag and tie knob input run before
/// [`CanvasGeometry::rebuild`](crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry::rebuild)
/// and use this context to avoid reading geometry while it is being written.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UnsettledCtx<'a> {
    graph_ctx: GraphCtx<'a>,
    input: CanvasInput,
}

impl<'a> UnsettledCtx<'a> {
    pub(super) const fn new(graph_ctx: GraphCtx<'a>, input: CanvasInput) -> Self {
        Self { graph_ctx, input }
    }

    pub(crate) const fn graph_ctx(self) -> GraphCtx<'a> {
        self.graph_ctx
    }

    pub(crate) const fn input(self) -> CanvasInput {
        self.input
    }

    /// Whether this frame's Esc cancels whatever gesture is in flight.
    pub(crate) const fn cancelled(self) -> bool {
        self.input.cancelled()
    }
}
