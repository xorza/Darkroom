//! [`Scribble`]: the breaker's polyline, and the targets it crosses.

use glam::Vec2;
use palantir::Rect;
use scenarium::{InputPort, NodeId, Subscription};

use crate::gui::pane::graph_ui::gesture::segments;
use crate::gui::pane::graph_ui::scene::wire::Wire;

/// Polyline samples closer than this on screen, in logical px, are dropped, so a slow drag does
/// not accumulate sub-pixel duplicates. On screen rather than in world units, so the spacing is
/// the same at every zoom.
const MIN_POINT_DISTANCE: f32 = 4.0;
/// Hard cap on the polyline length on screen, in logical px, each segment counted at the zoom it
/// was drawn at. Once hit, further points stop appending and the last segment is clamped to land
/// on the limit. With [`MIN_POINT_DISTANCE`] it holds a scribble to 500 segments, bounding the
/// per-frame intersection work at every zoom.
const MAX_BREAKER_LENGTH: f32 = 2000.0;

/// The breaker scribble: its samples, how far they run, and the three target sets a frame's
/// probing marks against them. Lives in inner-canvas world (pre-transform) coords.
///
/// These are buffers, not gesture state: they sit beside
/// [`BreakerUi`](crate::gui::pane::graph_ui::gesture::breaker_ui::BreakerUi)'s slot so a finished
/// gesture returns its allocations to the next one, as `SelectionUi::swept` and
/// `NodeUi::row_tracks` do. `BreakerUi::probe` hands them out only while latched, and
/// [`Self::restart`] is where a fresh gesture claims them.
///
/// Each `broken_*` collection is filled by one render pass's hit-test (via
/// `BreakerProbe::mark_broken_*`), drained on release into the matching severing `GraphIntent`,
/// and cleared with the others by `begin_frame`. Each pass visits its targets at most once per
/// frame, so there are no within-frame duplicates.
#[derive(Default, Debug)]
pub(crate) struct Scribble {
    pub(super) points: Vec<Vec2>,
    length: f32,
    /// The corners of the polyline's bounding box. Every segment lies inside it, so a target whose
    /// own box misses it is rejected before any segment test.
    lo: Vec2,
    hi: Vec2,
    /// Target input ports whose binding the breaker intersects, drained on release into an
    /// unbound `GraphIntent::SetInput`.
    pub(super) broken: Vec<InputPort>,
    /// Nodes whose body rect the breaker crosses, drained on release into
    /// `GraphIntent::RemoveNode`.
    pub(super) broken_node_ids: Vec<NodeId>,
    /// Subscriptions whose wire the breaker intersects, drained on release into
    /// `SetSubscription { to: false }`.
    pub(super) broken_subscriptions: Vec<Subscription>,
}

impl Scribble {
    /// Begins a fresh scribble at `p`, keeping every buffer's capacity. The one place a gesture's
    /// leftovers are dropped.
    pub(super) fn restart(&mut self, p: Vec2) {
        self.points.clear();
        self.points.push(p);
        self.length = 0.0;
        self.lo = p;
        self.hi = p;
        self.begin_frame();
    }

    /// Clears every `broken_*` collection at the start of a frame's probing.
    pub(super) fn begin_frame(&mut self) {
        self.broken.clear();
        self.broken_node_ids.clear();
        self.broken_subscriptions.clear();
    }

    pub(super) fn add_point(&mut self, p: Vec2, zoom: f32) {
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
    pub(super) fn intersects_rect(&self, rect: Rect) -> bool {
        if self.points.is_empty() {
            return false;
        }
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
    pub(super) fn intersects_wire(&self, wire: &Wire) -> bool {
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
