//! [`GlyphDrag`]: one in-flight wire drag between two kinds of glyph.

use glam::Vec2;

use crate::core::document::graph_view::GraphView;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::scene::glyph::Glyph;

/// One in-flight wire drag: the glyph the press latched (`from`), the compatible glyph
/// under the pointer (`snap`), and the pointer.
///
/// Both ends resolve their position out of the pass's geometry, so a drag survives node moves and
/// relayouts. An event drag flips the two kinds, hence separate `A` and `B`: a trigger-started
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

impl<A: Into<Glyph>, B: Into<Glyph>> GlyphDrag<A, B> {
    pub(crate) const fn new(from: A, at: Vec2) -> Self {
        Self {
            from,
            snap: None,
            at,
        }
    }

    /// The moving end of the preview curve: the snapped glyph's center once there is a target,
    /// else the pointer. `None` for a snap target not yet measured; the preview doesn't paint.
    pub(crate) fn free_end(self, geometry: &CanvasGeometry, view: &GraphView) -> Option<Vec2> {
        match self.snap {
            Some(glyph) => geometry.center(view, glyph),
            None => Some(self.at),
        }
    }
}
