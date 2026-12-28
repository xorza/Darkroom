//! [`Scribble`]: the breaker's polyline, and the targets it crosses.

use glam::Vec2;
use palantir::Rect;

use crate::gui::pane::graph_ui::probe::segments;
use crate::gui::pane::graph_ui::scene::wire::Wire;

/// Polyline samples closer than this on screen, in logical px, are dropped, so a slow drag does
/// not accumulate sub-pixel duplicates. On screen rather than in world units, so the spacing is
/// the same at every zoom.
const MIN_POINT_DISTANCE: f32 = 4.0;
/// The most segments a scribble holds, bounding the per-frame intersection work at every zoom.
const MAX_SEGMENTS: u16 = 500;
/// Hard cap on the polyline length on screen, in logical px, each segment counted at the zoom it
/// was drawn at. Once hit, further points stop appending and the last segment is clamped to land
/// on the limit.
const MAX_BREAKER_LENGTH: f32 = MAX_SEGMENTS as f32 * MIN_POINT_DISTANCE;

/// The breaker scribble: its samples and how far they run. Lives in inner-canvas world
/// (pre-transform) coords.
#[derive(Debug)]
pub(crate) struct Scribble {
    pub(crate) points: Vec<Vec2>,
    length: f32,
    /// The corners of the polyline's bounding box. Every segment lies inside it, so a target whose
    /// own box misses it is rejected before any segment test.
    lo: Vec2,
    hi: Vec2,
}

impl Scribble {
    pub(crate) fn new(at: Vec2) -> Self {
        let mut points = Vec::with_capacity(usize::from(MAX_SEGMENTS) + 1);
        points.push(at);
        Self {
            points,
            length: 0.0,
            lo: at,
            hi: at,
        }
    }

    pub(crate) fn add_point(&mut self, p: Vec2, zoom: f32) {
        debug_assert!(zoom > 0.0, "a zoom is positive");
        let last = *self.points.last().unwrap();
        let seg = last.distance(p) * zoom;
        if seg <= MIN_POINT_DISTANCE {
            return;
        }
        let remaining = MAX_BREAKER_LENGTH - self.length;
        if remaining <= 0.0 {
            return;
        }
        let (clamped, added) = if seg <= remaining {
            (p, seg)
        } else {
            let t = remaining / seg;
            (last + (p - last) * t, remaining)
        };
        self.points.push(clamped);
        self.length += added;
        self.lo = self.lo.min(clamped);
        self.hi = self.hi.max(clamped);
    }

    /// Whether the box `min..=max` lies wholly outside the polyline's own. Closed on both sides: a
    /// box that only touches still counts as overlapping.
    fn misses(&self, min: Vec2, max: Vec2) -> bool {
        max.x < self.lo.x || min.x > self.hi.x || max.y < self.lo.y || min.y > self.hi.y
    }

    fn segments(&self) -> impl Iterator<Item = [Vec2; 2]> + '_ {
        self.points.windows(2).map(|w| [w[0], w[1]])
    }

    /// True if the polyline crosses `rect`: any sample inside, or any segment crossing one of its
    /// four edges.
    pub(crate) fn intersects_rect(&self, rect: Rect) -> bool {
        let min = rect.min;
        let max = rect.max();
        if self.misses(min, max) {
            return false;
        }
        let inside = |p: Vec2| p.x >= min.x && p.x <= max.x && p.y >= min.y && p.y <= max.y;
        if self.points.iter().any(|&p| inside(p)) {
            return true;
        }
        let edges = [
            [Vec2::new(min.x, min.y), Vec2::new(max.x, min.y)],
            [Vec2::new(max.x, min.y), Vec2::new(max.x, max.y)],
            [Vec2::new(max.x, max.y), Vec2::new(min.x, max.y)],
            [Vec2::new(min.x, max.y), Vec2::new(min.x, min.y)],
        ];
        self.segments()
            .any(|segment| edges.iter().any(|&edge| segments::cross(segment, edge)))
    }

    /// True if any chord of `wire` crosses any breaker segment. Runs once per wire per frame while
    /// the gesture is active, so nothing is cached.
    pub(crate) fn intersects_wire(&self, wire: &Wire) -> bool {
        // A cubic stays inside its control points' box, and so does every chord between two of
        // its samples.
        let hull = wire.hull();
        if self.points.len() < 2 || self.misses(hull.min, hull.max()) {
            return false;
        }
        wire.chords().any(|chord| {
            self.segments()
                .any(|segment| segments::cross(chord, segment))
        })
    }
}

#[cfg(test)]
mod tests;
