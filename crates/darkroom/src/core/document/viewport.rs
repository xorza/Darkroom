//! [`Viewport`]: the affine camera a canvas or viewer looks through.

use glam::Vec2;
use palantir::Display;
use palantir::widget::domain::EPS;
use serde::{Deserialize, Serialize};

use crate::core::document::reach;

/// An affine 2D camera: `local = pan + zoom * content`. On the graph canvas, `pan` is a
/// canvas-local pixel offset and `zoom` a world scale factor. In the image viewer, `pan` is the
/// image's pane-local pixel offset and `zoom` is display pixels per texel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Viewport {
    pub(crate) pan: Vec2,
    pub(crate) zoom: f32,
}

impl Viewport {
    /// The zooms a graph's canvas takes, both ends included.
    pub(crate) const CANVAS_ZOOM_MIN: f32 = 0.1;
    pub(crate) const CANVAS_ZOOM_MAX: f32 = 5.0;

    /// Invert the camera: a point in the surface's local space to the content point under it.
    /// The graph canvas calls its content space "world".
    pub(crate) fn to_world(self, local: Vec2) -> Vec2 {
        (local - self.pan) / self.zoom
    }

    /// Where `world` shows in the surface's local space, the way back of [`Self::to_world`].
    pub(crate) fn to_local(self, world: Vec2) -> Vec2 {
        world * self.zoom + self.pan
    }

    /// This camera as a surface on `display` draws it: the pan landed where the display lands a
    /// translation ([`Display::land_translation`]), and a zoom within palantir's [`EPS`] of 1 at
    /// exactly 1. The stored camera stays exact, so a zoom about the pointer keeps its pivot.
    pub(crate) fn landed(self, display: Display) -> Self {
        let zoom = if (self.zoom - 1.0).abs() < EPS {
            1.0
        } else {
            self.zoom
        };
        Self {
            pan: display.land_translation(self.pan),
            zoom,
        }
    }

    /// Whether a graph's canvas takes this camera, and so its file. The image viewer's is rebuilt
    /// each session and never asked.
    pub(crate) fn is_valid(self) -> bool {
        reach::is_reachable(self.pan)
            && (Self::CANVAS_ZOOM_MIN..=Self::CANVAS_ZOOM_MAX).contains(&self.zoom)
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan: Vec2::ZERO,
            zoom: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{UVec2, Vec2};
    use palantir::{Display, Harness, SystemScale};

    use crate::core::document::viewport::Viewport;

    fn display(scale: f32, pixel_snap: bool) -> Display {
        let mut harness = Harness::builder(UVec2::new(64, 64))
            .system_scale(SystemScale::new(scale).unwrap())
            .pixel_snap(pixel_snap)
            .build();
        harness.frame(|_| {});
        harness.window().display()
    }

    /// The pan lands on whole physical px, half away from zero: at 2× 10.3 → 20.6 physical → 21
    /// → 10.5, and −4.3 → −4.5; at 1× 10.3 → 10 and −4.6 → −5. A zoom within palantir's 1e-4 of
    /// 1, 1.00005 or 0.99995, lands at exactly 1, and 1.0002 past it stays. A display that does
    /// not snap keeps the pan as it is but still lands the zoom.
    #[test]
    fn a_camera_lands_its_pan_on_physical_px_and_its_zoom_near_one_on_one() {
        let camera = |x: f32, y: f32, zoom: f32| Viewport {
            pan: Vec2::new(x, y),
            zoom,
        };
        for (label, display, stored, landed) in [
            (
                "2×",
                display(2.0, true),
                camera(10.3, -4.3, 1.00005),
                camera(10.5, -4.5, 1.0),
            ),
            (
                "1×",
                display(1.0, true),
                camera(10.3, -4.6, 0.99995),
                camera(10.0, -5.0, 1.0),
            ),
            (
                "past the tolerance",
                display(1.0, true),
                camera(3.0, 4.0, 1.0002),
                camera(3.0, 4.0, 1.0002),
            ),
            (
                "unsnapped",
                display(2.0, false),
                camera(10.3, -4.3, 1.00005),
                camera(10.3, -4.3, 1.0),
            ),
        ] {
            assert_eq!(stored.landed(display), landed, "{label}");
        }
    }

    /// At zoom 2 with the pan (10, -4), world (3, 5) shows at (16, 6), and leads back.
    #[test]
    fn a_point_goes_through_the_camera_and_back() {
        let camera = Viewport {
            pan: Vec2::new(10.0, -4.0),
            zoom: 2.0,
        };
        let world = Vec2::new(3.0, 5.0);
        assert_eq!(camera.to_local(world), Vec2::new(16.0, 6.0));
        assert_eq!(camera.to_world(camera.to_local(world)), world);
    }

    /// A graph's camera has a pan within 2²⁴ and a zoom from 0.1 to 5, every end included.
    #[test]
    fn a_graph_takes_a_camera_within_its_reach_and_its_zooms() {
        let zoom = |zoom| Viewport {
            pan: Vec2::ZERO,
            zoom,
        };
        let pan = |pan| Viewport { pan, zoom: 1.0 };
        for (camera, valid) in [
            (pan(Vec2::new(10.0, -20.0)), true),
            (pan(Vec2::new(0.0, -16_777_216.0)), true),
            (pan(Vec2::new(0.0, -16_777_218.0)), false),
            (pan(Vec2::new(f32::NAN, 0.0)), false),
            (pan(Vec2::new(0.0, f32::INFINITY)), false),
            (zoom(-1.0), false),
            (zoom(0.0), false),
            (zoom(0.05), false),
            (zoom(0.1), true),
            (zoom(5.0), true),
            (zoom(5.1), false),
            (zoom(f32::NAN), false),
            (zoom(f32::INFINITY), false),
            (zoom(f32::NEG_INFINITY), false),
        ] {
            assert_eq!(camera.is_valid(), valid, "{camera:?}");
        }
    }
}
