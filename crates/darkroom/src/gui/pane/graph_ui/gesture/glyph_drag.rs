//! [`GlyphDrag`]: one in-flight wire drag between two glyph layers.

use glam::Vec2;
use palantir::DragState;
use scenarium::NodeId;

use crate::core::document::graph_view::GraphView;
use crate::gui::node_key::NodeKey;
use crate::gui::pane::graph_ui::scene::canvas_geometry::port_layer::PortLayer;

/// One in-flight wire drag: the glyph the press latched (`from`, a key in layer `A`) and the
/// compatible glyph under the pointer (`snap`, a key in layer `B`).
///
/// Identity-only: both ends resolve their position out of `CanvasGeometry` every frame, so a drag
/// survives node moves and relayouts. An event drag flips the two domains, hence separate `A` and
/// `B`: a trigger-started drag is a `GlyphDrag<TriggerPort, EventPort>`, an event-started one the
/// reverse.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct GlyphDrag<A, B> {
    pub(crate) from: A,
    /// Compatible glyph under the pointer: the preview's snap end, the forced hover highlight, and
    /// what a release commits against.
    pub(crate) snap: Option<B>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GlyphStep {
    Held,
    Released,
    Dropped,
}

impl<A: NodeKey, B: NodeKey> GlyphDrag<A, B> {
    pub(crate) const fn new(from: A) -> Self {
        Self { from, snap: None }
    }

    /// Latches on the glyph that began a drag this frame, when `accepts` takes it.
    pub(crate) fn latch(layer: &PortLayer<A>, accepts: impl FnOnce(A) -> bool) -> Option<Self> {
        layer
            .started_drag()
            .filter(|&key| accepts(key))
            .map(Self::new)
    }

    /// The node the fixed end hangs off.
    pub(crate) fn node(self) -> NodeId {
        self.from.node()
    }

    /// How the press that latched this drag stands: only a release commits it. One cut off, or
    /// whose glyph an edit took under it, a node or a port alone, ends with nothing.
    pub(crate) fn step(self, layer: &PortLayer<A>) -> GlyphStep {
        match layer.drag(self.from) {
            DragState::Started { .. } | DragState::Active { .. } => GlyphStep::Held,
            DragState::Stopped => GlyphStep::Released,
            DragState::Cut | DragState::None => GlyphStep::Dropped,
        }
    }

    /// The moving end of the preview curve: the snapped glyph's center once there is a target,
    /// else `pointer` in canvas-world coords (see
    /// [`world_pointer`](crate::gui::pane::graph_ui::canvas::world_pointer)). `None` when neither
    /// resolves (pointer off-window, or a snap target not yet measured); the preview doesn't paint.
    pub(crate) fn free_end(
        self,
        pointer: Option<Vec2>,
        layer: &PortLayer<B>,
        view: &GraphView,
    ) -> Option<Vec2> {
        match self.snap {
            Some(key) => layer.center(view, key),
            None => pointer,
        }
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{EventPort, NodeId, PortId};

    use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;

    /// A drag off either end of an event wire resolves the same owning node, and a fresh drag has
    /// no target yet.
    #[test]
    fn a_drag_resolves_its_node_from_either_end() {
        let node = NodeId::unique();
        let emitter = EventPort {
            node_id: node,
            event: PortId::new(1),
        };
        assert_eq!(GlyphDrag::<EventPort, NodeId>::new(emitter).node(), node);
        assert_eq!(GlyphDrag::<NodeId, EventPort>::new(node).node(), node);
        assert_eq!(GlyphDrag::<EventPort, NodeId>::new(emitter).snap, None);
    }
}
