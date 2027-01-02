//! Canvas viewport gesture: middle-drag and touchpad pan, wheel and pinch zoom-about-cursor
//! within the canvas's [`ZoomRange`], a drag on the zoom control, and the camera commands' framings. The gesture emits
//! `Navigation::SetViewport`, the one way the document's camera moves.

pub(crate) mod camera_gesture;

use std::f32::consts::{FRAC_1_SQRT_2, SQRT_2};

use common::Libm;
use glam::Vec2;
use palantir::{Rect, Size};

use crate::core::document::item_id::ItemId;
use crate::core::document::viewport::Viewport;
use crate::gui::frame::view_framing::{ViewFraming, ZoomStep};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::zoom_range::ZoomRange;

const CANVAS_ZOOM: ZoomRange = ZoomRange {
    min: Viewport::CANVAS_ZOOM_MIN,
    max: Viewport::CANVAS_ZOOM_MAX,
};

const FIT_MARGIN: f32 = 40.0;

/// The zooms Zoom In and Zoom Out step between: `2^(n/2)` inside [`CANVAS_ZOOM`], and its two
/// ends. Each rung is a power of two or one times `√2`, so none carries a rounding of the one
/// before.
const ZOOM_LADDER: [f32; 13] = [
    CANVAS_ZOOM.min,
    0.125,
    0.25 * FRAC_1_SQRT_2,
    0.25,
    0.5 * FRAC_1_SQRT_2,
    0.5,
    FRAC_1_SQRT_2,
    1.0,
    SQRT_2,
    2.0,
    2.0 * SQRT_2,
    4.0,
    CANVAS_ZOOM.max,
];

/// The travel along `x − y`, in logical px, that doubles the zoom while the zoom control is
/// dragged: 200 px, so the canvas's 10 % to 500 % takes about 1,130 px.
const SCRUB_DOUBLING_PX: f32 = 200.0;

/// How near a rung, as a share of it, a zoom counts as on it: a step shorter than a thousandth of
/// it would move a 1000 px pane's edge by under a pixel, a press that shows nothing.
const RUNG_SLACK: f32 = 1e-3;

impl ViewFraming {
    /// Whether the size of the nodes is part of it.
    pub(crate) const fn reads_nodes(self) -> bool {
        !matches!(self, Self::Step(_))
    }

    /// The camera this framing gives, or `None` when there's nothing to frame: an empty selection,
    /// nothing to fit, or a step past the ladder's end. `pane` is the size of the canvas on screen;
    /// node extents come from the geometry's cross-frame size cache, positions from the view.
    pub(crate) fn camera(
        self,
        pane: Vec2,
        graph_ctx: GraphCtx<'_>,
        geometry: &CanvasGeometry,
    ) -> Option<Viewport> {
        Some(match self {
            Self::Actual => actual_target(geometry, graph_ctx, pane),
            Self::Fit => fit_target(item_bounds(geometry, graph_ctx, Bounded::All)?, pane),
            Self::Selection => {
                if graph_ctx.selected().is_empty() {
                    return None;
                }
                fit_target(item_bounds(geometry, graph_ctx, Bounded::Selected)?, pane)
            }
            Self::Step(step) => step_target(graph_ctx.view().viewport, step, pane)?,
        })
    }
}

/// 1:1 zoom, centered on all content (world origin when the graph is empty).
fn actual_target(geometry: &CanvasGeometry, graph_ctx: GraphCtx<'_>, pane: Vec2) -> Viewport {
    let pan = match item_bounds(geometry, graph_ctx, Bounded::All) {
        Some(b) => pane * 0.5 - b.center(),
        None => Vec2::ZERO,
    };
    Viewport { pan, zoom: 1.0 }
}

/// `from` one rung along [`ZOOM_LADDER`], the content at the pane's center held there: `In` to
/// the lowest rung above the zoom, `Out` to the highest below it, so a step from between two
/// rungs lands on one and two opposite steps return. `None` at the ladder's end.
fn step_target(from: Viewport, step: ZoomStep, pane: Vec2) -> Option<Viewport> {
    let zoom = match step {
        ZoomStep::In => ZOOM_LADDER
            .into_iter()
            .find(|&rung| rung > from.zoom * (1.0 + RUNG_SLACK)),
        ZoomStep::Out => ZOOM_LADDER
            .into_iter()
            .rfind(|&rung| rung < from.zoom * (1.0 - RUNG_SLACK)),
    }?;
    let mut to = from;
    CANVAS_ZOOM.zoom_about(&mut to, pane * 0.5, zoom / from.zoom);
    // The rung itself, not the product that reached it.
    to.zoom = zoom;
    Some(to)
}

/// The camera a drag of the zoom control by `travel` gives from `anchor`, the camera where the
/// drag latched: right and up zoom in, left and down out, by `2^((x − y) / 200)` about the pane's
/// center, held to the canvas's range. Measured from the latch, as a pan drag is, so a dropped
/// frame cannot drift.
fn scrub_target(anchor: Viewport, travel: Vec2, pane: Vec2) -> Viewport {
    let factor = ((travel.x - travel.y) / SCRUB_DOUBLING_PX).libm_exp2();
    let mut to = anchor;
    CANVAS_ZOOM.zoom_about(&mut to, pane * 0.5, factor);
    to
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bounded {
    All,
    Selected,
}

/// World-space (inner-canvas pre-transform) bounding box of the framed nodes and ties. Each node's
/// rect comes from [`CanvasGeometry::node_world_rect`], not live responses, as culled off-screen
/// nodes record none and would drop out of the fit. A tie, and a node that has never measured,
/// counts as a point at its position; the fold is manual min/max, as `Rect::union` treats a
/// zero-size rect as identity and would discard that point. `None` when no item qualifies.
fn item_bounds(
    geometry: &CanvasGeometry,
    graph_ctx: GraphCtx<'_>,
    bounded: Bounded,
) -> Option<Rect> {
    let framed = |item| bounded == Bounded::All || graph_ctx.is_selected(item);
    let point = |pos| Rect {
        min: pos,
        size: Size::ZERO,
    };
    let nodes = graph_ctx
        .view()
        .node_placements
        .iter()
        .filter(|(node, _)| framed(ItemId::Node(**node)))
        .map(|(node, placed)| {
            geometry
                .node_world_rect(*node, placed.pos)
                .unwrap_or_else(|| point(placed.pos))
        });
    let ties = graph_ctx
        .view()
        .ties
        .iter()
        .filter(|(tie, _)| framed(ItemId::Tie(**tie)))
        .map(|(_, placed)| point(placed.pos));
    nodes
        .chain(ties)
        .map(|rect| (rect.min, rect.max()))
        .reduce(|(min, max), (rect_min, rect_max)| (min.min(rect_min), max.max(rect_max)))
        .map(|(min, max)| Rect::from_min_max(min, max))
}

/// Fit `bounds` (world coords) centered in a `viewport`-sized pane, leaving [`FIT_MARGIN`] on
/// every side. The scale is the tighter of the two per-axis fits, never magnified past 1:1 and
/// clamped to [`CANVAS_ZOOM`]. The bbox center lands at the viewport center through the
/// inner-canvas transform's `outer_local = pan + scale * world`.
fn fit_target(bounds: Rect, pane: Vec2) -> Viewport {
    let avail_x = (pane.x - 2.0 * FIT_MARGIN).max(1.0);
    let avail_y = (pane.y - 2.0 * FIT_MARGIN).max(1.0);
    // A sub-pixel extent (single node, or a flat row/column) doesn't constrain its axis, so the
    // other axis wins.
    let sx = if bounds.size.w > 1.0 {
        avail_x / bounds.size.w
    } else {
        f32::INFINITY
    };
    let sy = if bounds.size.h > 1.0 {
        avail_y / bounds.size.h
    } else {
        f32::INFINITY
    };
    let zoom = CANVAS_ZOOM.clamp(sx.min(sy).min(1.0));
    let pan = pane * 0.5 - bounds.center() * zoom;
    Viewport { pan, zoom }
}

#[cfg(test)]
mod tests;
