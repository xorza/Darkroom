//! [`CanvasScene`]: what the record passes of a canvas read off its layout and keep for the next.
//!
//! - **It is window state, not the app's.** Each pass writes it, a frame's second pass off the
//!   layout of its first, and the actions of the next frame read it as the canvas they landed on
//!   ([`CanvasCtx`](crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx)). As egui keeps what a widget
//!   measured in its [`Memory`](https://docs.rs/egui/latest/egui/struct.Memory.html). Refused: the
//!   pane's own fields, which a record could then not take shared; a widget's state row, which goes
//!   with the widget as another tab covers the pane, so each switch back would measure every node
//!   again.

use std::collections::HashMap;

use common::Id;
use palantir::Window;
use scenarium::GraphId;

use crate::core::document::graph_revision::GraphRevision;
use crate::core::document::viewport::Viewport;
use crate::core::document::wire_key::WireKey;
use crate::core::open_document::OpenDocument;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_bg::CanvasBg;
use crate::gui::pane::graph_ui::node_ui::NodeUi;
use crate::gui::pane::graph_ui::probe::breaker_probe::CutMarks;
use crate::gui::pane::graph_ui::probe::tie_probe::TieMarks;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::scene::tie_layout::{TieLayout, WireSpan};
use crate::gui::pane::graph_ui::scene::wire::WireForm;
use crate::gui::ui_action::Ui;

/// The scene of each graph a tab shows, of one document. The window holds one.
#[derive(Debug, Default)]
pub(crate) struct CanvasScenes {
    /// Node ids come back with a document opened again, so another one starts over.
    document: Option<Id<OpenDocument>>,
    scenes: HashMap<GraphId, CanvasScene>,
}

impl CanvasScenes {
    /// The scene the last record of `graph_ctx`'s graph left; `None` before its first.
    pub(crate) fn of<'a>(window: &'a Window, graph_ctx: GraphCtx<'_>) -> Option<&'a CanvasScene> {
        let held = window.singleton::<Self>()?;
        if held.document != Some(graph_ctx.open().id()) {
            return None;
        }
        held.scenes.get(&graph_ctx.graph())
    }

    /// The scene a record of `graph_ctx`'s graph draws into.
    pub(crate) fn enter(&mut self, graph_ctx: GraphCtx<'_>) -> &mut CanvasScene {
        self.belong_to(graph_ctx.open());
        self.scenes.entry(graph_ctx.graph()).or_default()
    }

    /// Drop the scene of each graph no tab of `open` shows.
    pub(crate) fn reconcile(&mut self, open: &OpenDocument) {
        self.belong_to(open);
        let layout = open.document().workspace().layout();
        self.scenes
            .retain(|&graph, _| layout.all_tabs().any(|tab| tab.graph() == Some(graph)));
    }

    fn belong_to(&mut self, open: &OpenDocument) {
        if self.document != Some(open.id()) {
            self.document = Some(open.id());
            self.scenes.clear();
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct CanvasScene {
    /// Port centers and node sizes. It outlives what a pass shows: a culled node's ports still
    /// resolve off it.
    pub(super) geometry: CanvasGeometry,
    pub(super) ties: TieLayout,
    /// What the strokes in flight cross, as the pass drew them.
    pub(super) cut: CutMarks,
    pub(super) tied: TieMarks,
    /// The wire the open menu's row under the pointer points at.
    pub(super) lit: Option<WireKey>,
    pub(super) bg: CanvasBg,
    /// The scratch of the node bodies.
    pub(super) node_ui: NodeUi,
    /// The camera the last pass drew through.
    camera: Viewport,
    /// The definition revision the last pass drew, which the rects of the next are laid out from.
    recorded_at: Option<u64>,
    /// The graph revision the node caches were last swept at; a node leaves only with a step that
    /// moves it.
    swept_at: Option<GraphRevision>,
}

impl CanvasScene {
    pub(crate) const fn geometry(&self) -> &CanvasGeometry {
        &self.geometry
    }

    pub(crate) const fn ties(&self) -> &TieLayout {
        &self.ties
    }

    pub(crate) const fn cut(&self) -> &CutMarks {
        &self.cut
    }

    pub(crate) const fn tied(&self) -> &TieMarks {
        &self.tied
    }

    pub(crate) const fn camera(&self) -> Viewport {
        self.camera
    }

    /// Whether every node of the document as it is now has a size here.
    pub(crate) fn has_measured(&self, graph_ctx: GraphCtx<'_>) -> bool {
        self.recorded_at == Some(graph_ctx.open().definition_revision())
            && !self.geometry.has_unmeasured()
    }

    /// Read the layout of the last pass, ahead of this one.
    pub(super) fn open_pass(&mut self, ui: &Ui, graph_ctx: GraphCtx<'_>) {
        let (graph, open) = (graph_ctx.graph(), graph_ctx.open());
        let revision = open.graph_revision(graph);
        if self.swept_at != Some(revision) {
            self.geometry
                .retain_nodes(|node_id| graph_ctx.body().holds(node_id));
            self.swept_at = Some(revision);
        }
        self.geometry.rebuild(ui, graph_ctx, self.recorded_at);
        self.recorded_at = Some(open.definition_revision());
        self.cut.clear();
        self.tied.clear();
    }

    /// Lay the ties out for a pass that draws `graph_ctx` through `camera`.
    pub(super) fn draw_through(&mut self, graph_ctx: GraphCtx<'_>, camera: Viewport) {
        self.camera = camera;
        let geometry = &self.geometry;
        self.ties.rebuild(graph_ctx.view(), |wire| {
            WireSpan::of(geometry, graph_ctx, wire, WireForm::of(graph_ctx, wire))
        });
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{CompoundId, GraphId, NodeId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::open_document::OpenDocument;
    use crate::gui::graph_ctx::test_internals::GraphCtxFixture;
    use crate::gui::pane::graph_ui::canvas_scene::{CanvasScene, CanvasScenes};
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

    /// A canvas's node caches are swept only when its graph's revision moved: a node removed
    /// behind the edit pipeline's back stays cached, and a removal through it sweeps every node
    /// gone by then.
    #[test]
    fn the_node_caches_are_swept_only_after_the_revision_moves() {
        let fixture = DocumentFixture::probes(2);
        let (stays, leaves) = (fixture.node(0), fixture.node(1));
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let cached = |h: &CanvasHarness, id: NodeId| h.geometry().caches_node(id);
        assert!(cached(&h, stays) && cached(&h, leaves));

        h.document_mut().remove_node(GraphId::Main, leaves);
        h.prime(1);
        assert!(cached(&h, leaves), "no revision move, no sweep");

        h.edit(GraphIntent::RemoveNode { node_id: stays });
        h.prime(1);
        assert!(!cached(&h, stays) && !cached(&h, leaves));
    }

    /// A scene lives while a tab shows its graph in the document it was drawn from: it goes with the
    /// tab, and with the document though another one shows the same graph id.
    #[test]
    fn a_scene_goes_with_its_tab_and_its_document() {
        let ctx = GraphCtxFixture::over(DocumentFixture::probes(1));
        let mut scenes = CanvasScenes::default();
        scenes.enter(ctx.graph_ctx());
        let closed = GraphId::Compound(CompoundId::from_u128(1));
        scenes.scenes.insert(closed, CanvasScene::default());
        scenes.reconcile(&ctx.open);
        assert!(scenes.scenes.keys().eq([&GraphId::Main]));

        scenes.reconcile(&OpenDocument::over(ctx.open.document().clone()));
        assert!(scenes.scenes.is_empty(), "the same document opened again");
    }
}
