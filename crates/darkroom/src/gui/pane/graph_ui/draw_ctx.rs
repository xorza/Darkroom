//! The narrower context the canvas's *drawing* half records against.

use palantir::Visibility;
use scenarium::Subscription;

use crate::core::document::item_id::ItemId;
use crate::core::document::viewport::Viewport;
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::scene::cull_region::CullRegion;
use crate::gui::pane::graph_ui::scene::detail_level::DetailLevel;
use crate::gui::pane::graph_ui::scene::glyph::Glyph;
use crate::gui::pane::graph_ui::selection::Selection;
use crate::gui::port_ref::PortRef;
use crate::gui::theme::Theme;

/// Read-only context threaded through everything the graph canvas records. `Copy`, so copying it
/// while a borrow of the scene's node pool is live keeps `draw_all`'s node loop borrow-clean. The
/// mutable sinks, the request queue and the breaker probe, stay separate params.
///
/// The draw level of the context chain, adding what only the paint pass knows: which nodes read as
/// selected and what the viewport keeps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DrawCtx<'a> {
    pub(super) graph_ctx: GraphCtx<'a>,
    /// The camera this pass draws through.
    pub(super) camera: Viewport,
    pub(super) geometry: &'a CanvasGeometry,
    /// The selection to paint: the committed set or, mid-rubber-band, the live sweep, so the
    /// gesture never writes its preview into the document.
    pub(super) selected: Selection<'a>,
    pub(super) cull: CullRegion,
    pub(super) detail: DetailLevel,
    /// The glyph the wire held would land on.
    pub(super) snapped: Option<Glyph>,
    /// The item recorded whatever the cull says; see
    /// [`Gestures::held_item`](crate::gui::pane::graph_ui::gesture::gestures::Gestures::held_item).
    pub(super) held: Option<ItemId>,
}

impl<'a> DrawCtx<'a> {
    pub(crate) const fn theme(self) -> &'a Theme {
        self.graph_ctx.theme()
    }

    pub(crate) const fn graph_ctx(self) -> GraphCtx<'a> {
        self.graph_ctx
    }

    pub(crate) const fn geometry(self) -> &'a CanvasGeometry {
        self.geometry
    }

    pub(crate) const fn cull(self) -> CullRegion {
        self.cull
    }

    pub(crate) const fn zoom(self) -> f32 {
        self.camera.zoom
    }

    pub(crate) const fn detail(self) -> DetailLevel {
        self.detail
    }

    pub(crate) const fn with_detail(mut self, detail: DetailLevel) -> Self {
        self.detail = detail;
        self
    }

    pub(crate) const fn words(self) -> Visibility {
        self.detail.words()
    }

    /// Whether `glyph` reads as hovered: it is under the pointer or started the held drag, or the held
    /// wire would land on it, as palantir gives a hover to no widget but the one that holds the drag.
    pub(crate) fn is_hovered(self, glyph: impl Into<Glyph>) -> bool {
        let glyph = glyph.into();
        self.geometry.is_hovered(glyph) || self.snapped == Some(glyph)
    }

    /// Whether the glyph at either end of `wire` is hovered. An end shows as one glyph a frame, the
    /// live or the ghost, so both are asked.
    pub(crate) fn wire_end_hovered(self, wire: WireKey) -> bool {
        let ends = match wire {
            WireKey::Data(DataWire { output, input }) => {
                [PortRef::from(output), PortRef::from(input)].map(Glyph::from)
            }
            WireKey::Event(Subscription { event, trigger }) => [event.into(), trigger.into()],
        };
        ends.into_iter()
            .any(|end| self.is_hovered(end) || self.is_hovered(end.ghost()))
    }

    pub(crate) fn is_held(self, item: ItemId) -> bool {
        self.held == Some(item)
    }

    pub(crate) fn is_selected(self, item: ItemId) -> bool {
        self.selected.contains(item)
    }
}
