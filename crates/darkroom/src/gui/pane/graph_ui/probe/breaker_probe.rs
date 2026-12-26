//! [`BreakerProbe`]: the breaker gesture as the canvas draw tests against it.

use palantir::Rect;
use scenarium::NodeId;

use crate::core::document::wire_key::WireKey;
use crate::gui::pane::graph_ui::probe::scribble::Scribble;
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
    pub(crate) const fn new(live: Option<&'a mut Scribble>) -> Self {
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

    /// Records `wire`, live or a ghost, as targeted by the breaker. Call only after a `crosses_*`
    /// check returned true; asserts a gesture is live, as do the other `mark_broken_*`.
    pub(crate) fn mark_broken_wire(&mut self, wire: WireKey) {
        self.live_scribble().broken.push(wire);
    }

    pub(crate) fn mark_broken_node(&mut self, id: NodeId) {
        self.live_scribble().broken_node_ids.push(id);
    }

    fn live_scribble(&mut self) -> &mut Scribble {
        self.live
            .as_deref_mut()
            .expect("mark_broken_* called with no live breaker gesture")
    }
}
