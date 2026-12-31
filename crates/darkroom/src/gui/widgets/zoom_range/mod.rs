//! [`ZoomRange`]: the zoom algebra a pannable, zoomable surface folds its scroll and pinch input
//! through, each surface with its own range.

use glam::Vec2;
use palantir::{Modifiers, ScrollInput, Size, Window, ZoomFactor};

use crate::core::document::viewport::Viewport;

/// The zoom of one wheel notch: small enough that a fast touchpad swipe under the command key, a few
/// lines in one frame, does not jump.
const NOTCH_ZOOM: f32 = 1.05;

/// What one frame's scroll and pinch input does on a surface: `crates/darkroom/AGENTS.md`, "A wheel
/// zooms, a touchpad pans".
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollFrame {
    /// The pointer, from the surface's corner.
    pivot: Vec2,
    /// How far the content scrolls, so the surface's pan goes the other way.
    scrolled: Vec2,
    zoom: ZoomFactor,
}

impl ScrollFrame {
    /// What `scroll` does on a surface of `pane`'s size.
    pub(crate) fn new(window: &Window, scroll: ScrollInput, pane: Size) -> Self {
        let ScrollInput {
            wheel,
            zoom,
            local,
            mods,
            ..
        } = scroll;
        let line_height = window.theme().text.line_height();
        let (scrolled, turned) = if mods.contains(Modifiers::CTRL) {
            (Vec2::ZERO, wheel.wheel_zoom(NOTCH_ZOOM, line_height))
        } else {
            (
                Vec2::new(wheel.pan(line_height, pane).x, wheel.pixels.y),
                ZoomFactor::from_wheel(NOTCH_ZOOM, wheel.notches.y),
            )
        };
        Self {
            pivot: local,
            scrolled,
            zoom: turned.compose(zoom),
        }
    }
}

/// The zoom factors a surface allows. Zoom deltas multiply in, clamped so a gesture can't drive the
/// zoom to 0 (the inverse transform would explode) or so large the world coordinates underflow. A
/// type rather than a pair of bounds, as the canvas and the image viewer pass different ranges into
/// the same folding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoomRange {
    pub(crate) min: f32,
    pub(crate) max: f32,
}

impl ZoomRange {
    /// Fold one frame's scroll and pinch input into `v`, clamped to this range. Drag panning stays
    /// with each caller, whose button policy differs.
    pub(crate) fn fold_scroll(self, v: &mut Viewport, frame: ScrollFrame) {
        v.pan -= frame.scrolled;
        if frame.zoom != ZoomFactor::ONE {
            self.zoom_about(v, frame.pivot, frame.zoom.get());
        }
    }

    /// Multiply `v`'s zoom by `factor`, keeping the world point under `pivot_local` under the same
    /// pane pixel. Clamps to this range widened to hold `v`'s own zoom, so a zoom outside it — a
    /// fit to a tiny or a huge image — steps back toward it and never against the step's
    /// direction. Non-finite and non-positive factors are ignored.
    pub(crate) fn zoom_about(self, v: &mut Viewport, pivot_local: Vec2, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let new_zoom = (v.zoom * factor).clamp(self.min.min(v.zoom), self.max.max(v.zoom));
        let effective = new_zoom / v.zoom;
        v.pan = pivot_local - (pivot_local - v.pan) * effective;
        v.zoom = new_zoom;
    }

    /// `zoom` held to this range.
    pub(crate) const fn clamp(self, zoom: f32) -> f32 {
        zoom.clamp(self.min, self.max)
    }
}

#[cfg(test)]
mod tests;
