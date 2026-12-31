//! [`CanvasCtx`]: a graph and the canvas the last record drew it on, which an action reads.

use glam::Vec2;
use palantir::{Drag, Rect, WidgetId, Window};

use crate::core::document::viewport::Viewport;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_scene::{CanvasScene, CanvasScenes};
use crate::gui::pane::graph_ui::wid;

/// A graph as the document has it now, and the canvas a press of it landed on: what the last
/// record measured, where the pane stands and the camera it drew through.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CanvasCtx<'a> {
    graph_ctx: GraphCtx<'a>,
    camera: Viewport,
    window: &'a Window,
    scene: &'a CanvasScene,
    pane: Rect,
}

impl<'a> CanvasCtx<'a> {
    /// `None` until the canvas first recorded, and once its tab is behind another.
    pub(crate) fn of(window: &'a Window, graph_ctx: GraphCtx<'a>) -> Option<Self> {
        Some(Self {
            graph_ctx,
            camera: graph_ctx.view().viewport.landed(window.display()),
            window,
            scene: CanvasScenes::of(window, graph_ctx)?,
            pane: window.layout_rect(canvas::outer_wid(graph_ctx.graph()))?,
        })
    }

    pub(crate) const fn graph_ctx(self) -> GraphCtx<'a> {
        self.graph_ctx
    }

    /// The camera the canvas shows now: the document's, [landed](Viewport::landed) on the display.
    /// Only what moves the camera reads the exact one.
    pub(crate) const fn camera(self) -> Viewport {
        self.camera
    }

    pub(crate) const fn window(self) -> &'a Window {
        self.window
    }

    pub(crate) const fn scene(self) -> &'a CanvasScene {
        self.scene
    }

    /// Where the pane stands in the window.
    pub(crate) const fn pane(self) -> Rect {
        self.pane
    }

    pub(crate) fn pane_size(self) -> Vec2 {
        Vec2::from(self.pane.size)
    }

    /// The world point at `at`, a place in the window, under the camera the canvas has now.
    pub(crate) fn world(self, at: Vec2) -> Vec2 {
        self.camera.to_world(at - self.pane.min)
    }

    /// The node that holds the widget `over`, as a [`Drag::over`] names one.
    pub(crate) fn node_under(self, over: Option<WidgetId>) -> Option<NodeCtx<'a>> {
        let (over, graph) = (over?, self.graph_ctx.graph());
        self.graph_ctx
            .nodes()
            .find(|node| self.window.is_within(over, wid::body(graph, node.node_id)))
    }

    /// The world point the press of `drag` went down on. The press and its way are of the canvas as
    /// last recorded, so its camera reads them; the way is in the space of the widget held, which on
    /// a node is the world's.
    pub(crate) fn pressed(self, grip: Grip, drag: &Drag) -> Vec2 {
        let (camera, local) = (self.scene.camera(), drag.at - self.pane.min);
        match grip {
            Grip::Canvas(_) => camera.to_world(local - drag.travel),
            Grip::Item(_)
            | Grip::Port(_)
            | Grip::Event(_)
            | Grip::Trigger(_)
            | Grip::Knob(_)
            | Grip::Zoom => camera.to_world(local) - drag.travel,
        }
    }
}
