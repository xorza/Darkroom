//! The canvas's frame-wide context: the graph plus the three facts the
//! input stage settles before any controller reads them.

use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_input::{CanvasGesture, CanvasInput};
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::unsettled_ctx::UnsettledCtx;

/// The graph canvas for this frame: the graph, plus the port and node geometry, the bare-canvas
/// gesture that latched, and whether Esc cancelled it.
///
/// Built from the [`UnsettledCtx`], so the compiler holds the three facts to one frame. It exists
/// only once the geometry is settled: the input steps that run before [`CanvasGeometry::rebuild`]
/// take the [`UnsettledCtx`], and `bake_snap_hover`, which needs the table `&mut` again, ends this
/// one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CanvasCtx<'a> {
    graph_ctx: GraphCtx<'a>,
    input: CanvasInput,
    geometry: &'a CanvasGeometry,
}

impl<'a> CanvasCtx<'a> {
    pub(super) const fn new(unsettled: UnsettledCtx<'a>, geometry: &'a CanvasGeometry) -> Self {
        Self {
            graph_ctx: unsettled.graph_ctx(),
            input: unsettled.input(),
            geometry,
        }
    }

    pub(crate) const fn graph_ctx(self) -> GraphCtx<'a> {
        self.graph_ctx
    }

    pub(crate) const fn geometry(self) -> &'a CanvasGeometry {
        self.geometry
    }

    pub(super) const fn input(self) -> CanvasInput {
        self.input
    }

    /// Which bare-canvas gesture latched this frame, if any.
    pub(super) const fn gesture(self) -> Option<CanvasGesture> {
        self.input.gesture
    }

    pub(super) const fn cancelled(self) -> bool {
        self.input.cancelled()
    }
}
