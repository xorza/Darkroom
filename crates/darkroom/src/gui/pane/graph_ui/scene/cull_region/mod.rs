//! Record-time visibility culling for the graph canvas: only items that intersect the viewport are
//! recorded, so an off-screen graph costs no measure, arrange or paint. Pure world-space math;
//! [`crate::gui::pane::graph_ui::GraphUi::record`] resolves one [`CullRegion`] per frame and
//! threads it through every canvas item.

use glam::Vec2;
use palantir::{Rect, Size};

use crate::core::document::viewport::Viewport;

/// World units a wire or a band paints past its rect at most: its stroke, and its halo.
const STROKE_MARGIN: f32 = 16.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct CullRegion {
    visible: Option<Rect>,
    /// World units a node paints past its body.
    node_margin: f32,
}

impl CullRegion {
    /// The region `viewport` shows of a canvas of `size`, which keeps everything while the
    /// canvas has not been measured. The inner canvas fills the outer one, so their local
    /// spaces share an origin. A node paints up to `node_margin` past its body, in world units.
    pub(crate) fn new(size: Option<Size>, viewport: &Viewport, node_margin: f32) -> Self {
        let visible = size.map(|size| {
            let min = viewport.to_world(Vec2::ZERO);
            let max = viewport.to_world(Vec2::new(size.w, size.h));
            Rect::from_min_max(min, max)
        });
        Self {
            visible,
            node_margin,
        }
    }

    /// Unmeasured nodes stay recorded until their size becomes known.
    pub(crate) fn keeps_node(self, rect: Option<Rect>) -> bool {
        rect.is_none_or(|rect| self.reached_by(rect, self.node_margin))
    }

    /// Whether what strokes in `rect` paints in view.
    pub(crate) fn keeps_rect(self, rect: Rect) -> bool {
        self.reached_by(rect, STROKE_MARGIN)
    }

    /// Whether `rect` comes within `margin` of the visible region, edges included. A closed test,
    /// not `Rect::intersects`, which needs a shared area: a level wire's control hull has no height,
    /// and its stroke paints all the same.
    fn reached_by(self, rect: Rect, margin: f32) -> bool {
        self.visible.is_none_or(|visible| {
            let visible = visible.inflated(margin);
            let (seen, reach) = (visible.max(), rect.max());
            rect.min.x <= seen.x
                && visible.min.x <= reach.x
                && rect.min.y <= seen.y
                && visible.min.y <= reach.y
        })
    }
}

#[cfg(test)]
mod tests;
