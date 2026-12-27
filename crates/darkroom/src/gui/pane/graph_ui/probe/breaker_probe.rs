//! [`BreakerProbe`]: the breaker gesture as the canvas draw tests against it.

use palantir::Rect;
use scenarium::NodeId;

use crate::core::document::wire_key::WireKey;
use crate::gui::pane::graph_ui::probe::scribble::Scribble;
use crate::gui::pane::graph_ui::scene::wire::Wire;

/// What the scribble crosses, as one pass drew it: what a release cuts. Kept apart from the
/// scribble, which the app holds, as only a record knows the geometry.
#[derive(Debug, Default)]
pub(crate) struct CutMarks {
    /// Live wires and ghosts.
    pub(crate) wires: Vec<WireKey>,
    pub(crate) nodes: Vec<NodeId>,
}

impl CutMarks {
    pub(crate) fn clear(&mut self) {
        self.wires.clear();
        self.nodes.clear();
    }
}

/// The scribble in flight, threaded through node and wire rendering so intersection tests run
/// inline with the draw that knows the geometry. Everything it tests against is in the polyline's
/// own frame (inner-canvas pre-transform world coords), so the probe converts nothing.
#[derive(Debug)]
pub(crate) struct BreakerProbe<'a> {
    live: Option<&'a Scribble>,
    marks: &'a mut CutMarks,
}

impl<'a> BreakerProbe<'a> {
    pub(crate) const fn new(live: Option<&'a Scribble>, marks: &'a mut CutMarks) -> Self {
        Self { live, marks }
    }

    /// True if a breaker gesture is live this frame.
    pub(crate) const fn is_active(&self) -> bool {
        self.live.is_some()
    }

    /// True if the breaker polyline crosses `wire`; false when none is live, so renderers can call
    /// it unconditionally.
    pub(crate) fn crosses_wire(&self, wire: &Wire) -> bool {
        self.live.is_some_and(|s| s.intersects_wire(wire))
    }

    /// True if the breaker polyline crosses `rect`; false when none is live.
    pub(crate) fn crosses_rect(&self, rect: Rect) -> bool {
        self.live.is_some_and(|s| s.intersects_rect(rect))
    }

    /// Records `wire`, live or a ghost, as targeted by the breaker, which crosses it.
    pub(crate) fn mark_broken_wire(&mut self, wire: WireKey) {
        debug_assert!(self.is_active(), "no scribble crosses {wire:?}");
        self.marks.wires.push(wire);
    }

    /// [`Self::mark_broken_wire`] for a node.
    pub(crate) fn mark_broken_node(&mut self, id: NodeId) {
        debug_assert!(self.is_active(), "no scribble crosses {id:?}");
        self.marks.nodes.push(id);
    }
}
