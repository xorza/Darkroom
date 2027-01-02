//! [`CanvasCtx`]: a graph and the canvas the last record drew it on, which an action reads; and
//! [`Aim`]: where on it a command acts.

use glam::Vec2;
use palantir::{Drag, Rect, WidgetId, Window};

use crate::core::document::viewport::Viewport;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::canvas_place::CanvasPlace;
use crate::gui::pane::graph_ui::canvas_scene::{CanvasScene, CanvasScenes};
use crate::gui::pane::graph_ui::wid;

/// A graph as the document has it now, and the canvas a press of it landed on: what the last
/// record measured, where the pane stands and the camera it drew through.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CanvasCtx<'a> {
    graph_ctx: GraphCtx<'a>,
    window: &'a Window,
    scene: &'a CanvasScene,
    place: CanvasPlace,
}

impl<'a> CanvasCtx<'a> {
    /// `None` until the canvas first recorded, and once its tab is behind another.
    pub(crate) fn of(window: &'a Window, graph_ctx: GraphCtx<'a>) -> Option<Self> {
        Some(Self {
            graph_ctx,
            window,
            scene: CanvasScenes::of(window, graph_ctx)?,
            place: CanvasPlace {
                pane: window.layout_rect(wid::outer_canvas(graph_ctx.graph()))?,
                camera: graph_ctx.view().viewport.landed(window.display()),
            },
        })
    }

    pub(crate) const fn graph_ctx(self) -> GraphCtx<'a> {
        self.graph_ctx
    }

    /// The camera the canvas shows now: the document's, [landed](Viewport::landed) on the display.
    /// Only what moves the camera reads the exact one.
    pub(crate) const fn camera(self) -> Viewport {
        self.place.camera
    }

    pub(crate) const fn window(self) -> &'a Window {
        self.window
    }

    pub(crate) const fn scene(self) -> &'a CanvasScene {
        self.scene
    }

    /// Where the pane stands in the window.
    pub(crate) const fn pane(self) -> Rect {
        self.place.pane
    }

    pub(crate) fn pane_size(self) -> Vec2 {
        Vec2::from(self.place.pane.size)
    }

    /// The world point at `at`, a place in the window, under the camera the canvas has now.
    pub(crate) fn world(self, at: Vec2) -> Vec2 {
        self.place.world_point(at)
    }

    /// The node that holds the widget `over`, as a [`Drag::over`] names one.
    pub(crate) fn node_under(self, over: Option<WidgetId>) -> Option<NodeCtx<'a>> {
        let (over, graph) = (over?, self.graph_ctx.graph());
        let mut placed = self.graph_ctx.view().node_placements.keys();
        let node = placed.find(|&&node| self.window.is_within(over, wid::body(graph, node)))?;
        self.graph_ctx.node(*node)
    }

    /// The world point the press of `drag` went down on. The press and its way are of the canvas as
    /// last recorded, so its camera reads them; the way is in the space of the widget held, which on
    /// a node is the world's.
    pub(crate) fn pressed(self, grip: Grip, drag: &Drag) -> Vec2 {
        let recorded = CanvasPlace {
            camera: self.scene.camera(),
            ..self.place
        };
        match grip {
            Grip::Canvas(_) => recorded.world_point(drag.at - drag.travel),
            Grip::Item(_)
            | Grip::Port(_)
            | Grip::Event(_)
            | Grip::Trigger(_)
            | Grip::Knob(_)
            | Grip::Zoom => recorded.world_point(drag.at) - drag.travel,
        }
    }
}

/// Where a command that names no place acts on a graph pane.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Aim {
    /// In the window's logical pixels.
    pub(crate) window: Vec2,
    pub(crate) world: Vec2,
}

impl Aim {
    /// `at`, a place in the window, or the pane's center when that is outside it or there is none,
    /// as of a pick from the menu bar.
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
