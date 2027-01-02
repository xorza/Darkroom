//! [`CanvasPlace`]: where a graph's canvas stands in the window, and the way between the two.

use glam::Vec2;
use palantir::Rect;

use crate::core::document::viewport::Viewport;

/// The pane a canvas fills and the camera it is drawn through.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CanvasPlace {
    pub(crate) pane: Rect,
    /// [Landed](Viewport::landed) on the display, as the canvas draws.
    pub(crate) camera: Viewport,
}

impl CanvasPlace {
    /// Where `world` shows in the window, on or off the pane.
    pub(crate) fn window_point(self, world: Vec2) -> Vec2 {
        self.pane.min + self.camera.to_local(world)
    }

    /// The world point at `at`, a place in the window; the way back of [`Self::window_point`].
    pub(crate) fn world_point(self, at: Vec2) -> Vec2 {
        self.camera.to_world(at - self.pane.min)
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use palantir::Rect;

    use crate::core::document::viewport::Viewport;
    use crate::gui::pane::graph_ui::canvas_place::CanvasPlace;

    /// A pane at (100, 40) under a pan of (10, −20) at zoom 2: the world's (3, 4) shows at
    /// (100 + 10 + 6, 40 − 20 + 8) = (116, 28), and that place is the same point again.
    #[test]
    fn a_world_point_shows_past_the_pane_and_the_camera() {
        let place = CanvasPlace {
            pane: Rect::new(100.0, 40.0, 300.0, 200.0),
            camera: Viewport {
                pan: Vec2::new(10.0, -20.0),
                zoom: 2.0,
            },
        };
        let (world, shown) = (Vec2::new(3.0, 4.0), Vec2::new(116.0, 28.0));
        assert_eq!(place.window_point(world), shown);
        assert_eq!(place.world_point(shown), world);
    }
}
