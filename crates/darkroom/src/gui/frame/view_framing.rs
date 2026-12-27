//! [`ViewFraming`]: a one-shot move of the graph's camera.

/// A descriptor resolved at its call site into a `GraphIntent::SetViewport`, never queued itself.
/// Here and not in the canvas, which resolves it, as a
/// [`CanvasAction`](crate::gui::frame::canvas_action::CanvasAction) names it and this module
/// imports no surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ViewFraming {
    /// 1:1 zoom, centered on all nodes (world origin when empty): Zoom to 100%.
    Actual,
    Fit,
    /// Fit the selected nodes; a no-op when nothing is selected.
    Selection,
    /// One rung along the zoom ladder, about the pane's center.
    Step(ZoomStep),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ZoomStep {
    In,
    Out,
}
