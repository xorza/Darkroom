//! [`GlyphDrag`]: one in-flight wire drag between two glyph layers.

use glam::Vec2;

use crate::core::document::graph_view::GraphView;
use crate::gui::node_key::NodeKey;
use crate::gui::pane::graph_ui::scene::canvas_geometry::port_layer::PortLayer;

/// One in-flight wire drag: the glyph the press latched (`from`, a key in layer `A`), the
/// compatible glyph under the pointer (`snap`, a key in layer `B`), and the pointer.
///
/// Both ends resolve their position out of the pass's geometry, so a drag survives node moves and
/// relayouts. An event drag flips the two domains, hence separate `A` and `B`: a trigger-started
/// drag is a `GlyphDrag<TriggerPort, EventPort>`, an event-started one the reverse.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct GlyphDrag<A, B> {
    pub(crate) from: A,
    /// Compatible glyph under the pointer: the preview's snap end, the forced hover highlight, and
    /// what a release commits against.
    pub(crate) snap: Option<B>,
    /// The pointer, in the world.
    pub(crate) at: Vec2,
}

impl<A: NodeKey, B: NodeKey> GlyphDrag<A, B> {
    pub(crate) const fn new(from: A, at: Vec2) -> Self {
        Self {
            from,
            snap: None,
            at,
        }
    }

    /// The moving end of the preview curve: the snapped glyph's center once there is a target,
    /// else the pointer. `None` for a snap target not yet measured; the preview doesn't paint.
    pub(crate) fn free_end(self, layer: &PortLayer<B>, view: &GraphView) -> Option<Vec2> {
        match self.snap {
            Some(key) => layer.center(view, key),
            None => Some(self.at),
        }
    }
}
