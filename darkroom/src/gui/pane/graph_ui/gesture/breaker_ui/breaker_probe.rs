//! [`BreakerProbe`]: the breaker gesture as the canvas draw tests against it.

use palantir::Rect;
use scenarium::{InputPort, NodeId, Subscription};

use crate::gui::pane::graph_ui::gesture::breaker_ui::scribble::Scribble;
use crate::gui::pane::graph_ui::scene::wire::Wire;

/// The active gesture, threaded through node and wire rendering so intersection tests run inline
/// with the draw that knows the geometry. Everything it tests against is in the polyline's own
/// frame (inner-canvas pre-transform world coords), so the probe converts nothing.
#[derive(Debug)]
pub(crate) struct BreakerProbe<'a> {
    /// The live scribble, or `None` when no gesture is in flight. Handed out by
    /// [`BreakerUi::probe`](crate::gui::pane::graph_ui::gesture::breaker_ui::BreakerUi::probe)
    /// only while its slot is latched, so a stale scribble is unreachable.
    live: Option<&'a mut Scribble>,
}

impl<'a> BreakerProbe<'a> {
    pub(super) const fn new(live: Option<&'a mut Scribble>) -> Self {
        Self { live }
    }

    /// True if a breaker gesture is live this frame.
    pub(crate) const fn is_active(&self) -> bool {
        self.live.is_some()
    }

    /// True if the breaker polyline crosses `wire`; false when none is live, so renderers can call
    /// it unconditionally.
    pub(crate) fn crosses_wire(&self, wire: &Wire) -> bool {
        self.live
            .as_deref()
            .is_some_and(|s| s.intersects_wire(wire))
    }

    /// True if the breaker polyline crosses `rect`; false when none is live.
    pub(crate) fn crosses_rect(&self, rect: Rect) -> bool {
        self.live
            .as_deref()
            .is_some_and(|s| s.intersects_rect(rect))
    }

    /// Records `addr`'s input binding as targeted by the breaker. Call only after a `crosses_*`
    /// check returned true; asserts a gesture is live, as do the other `mark_broken_*`.
    pub(crate) fn mark_broken_input(&mut self, addr: InputPort) {
        self.live_scribble().broken.push(addr);
    }

    pub(crate) fn mark_broken_node(&mut self, id: NodeId) {
        self.live_scribble().broken_node_ids.push(id);
    }

    pub(crate) fn mark_broken_subscription(&mut self, s: Subscription) {
        self.live_scribble().broken_subscriptions.push(s);
    }

    fn live_scribble(&mut self) -> &mut Scribble {
        self.live
            .as_deref_mut()
            .expect("mark_broken_* called with no live breaker gesture")
    }
}
