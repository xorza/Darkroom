//! The fixture a test reads a graph back through: everything a [`GraphCtx`] composes, owned
//! together so one can be handed out from a `&mut` borrow. One level up from [`DocumentFixture`].

use palantir::ColorScheme;
use scenarium::{GraphId, Library, Node, NodeId, ProgramId, RunPhase, RunSummary};

use crate::core::document::internals::{self, DocumentFixture};
use crate::core::document::item_id::ItemId;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::replace_plan::ReplacePlan;
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::open_document::OpenDocument;
use crate::core::shared_library::SharedLibrary;
use crate::core::status_log::StatusLog;
use crate::core::wake;
use crate::core::worker_record::WorkerRecord;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::theme::Theme;

/// An [`OpenDocument`], which is what a [`GraphCtx`] takes, and the theme, library and run a
/// context resolves it against. It starts saved; a test about the unsaved-changes dot sets
/// [`OpenDocument::is_dirty`] on it.
#[derive(Debug)]
pub(crate) struct GraphCtxFixture {
    pub(crate) open: OpenDocument,
    pub(crate) library: Library,
    pub(crate) worker_record: WorkerRecord,
    pub(crate) previews: PreviewStore,
    pub(crate) shared: SharedLibrary,
    pub(crate) theme: Theme,
}

impl Default for GraphCtxFixture {
    fn default() -> Self {
        Self {
            open: OpenDocument::default(),
            library: Library::default(),
            worker_record: WorkerRecord::default(),
            previews: PreviewStore::new(wake::internals::noop()),
            shared: SharedLibrary::default(),
            theme: Theme::new(ColorScheme::Dark),
        }
    }
}

impl GraphCtxFixture {
    /// Takes a [`DocumentFixture`] or anything that converts into one, as a
    /// [`TestGraph`](scenarium::internals::test_graph::TestGraph).
    pub(crate) fn over(fixture: impl Into<DocumentFixture>) -> Self {
        let DocumentFixture { document, library } = fixture.into();
        Self {
            open: OpenDocument::over(document),
            library,
            ..Self::default()
        }
    }

    pub(crate) fn with_selection(mut self, selected: impl IntoIterator<Item = NodeId>) -> Self {
        self.open
            .document_mut()
            .main_view
            .selected
            .extend(selected.into_iter().map(ItemId::Node));
        self
    }

    /// The `i`th node in placement order, as [`DocumentFixture::node`].
    pub(crate) fn node(&self, i: usize) -> NodeId {
        internals::nth_in_paint_order(&self.open.document().main_view, i)
    }

    /// Take in `summary` as the completed run of the document's nodes it names.
    pub(crate) fn complete(&mut self, summary: RunSummary) {
        self.worker_record.complete(
            self.open.document(),
            &self.library,
            summary,
            &mut StatusLog::default(),
        );
    }

    /// Take in `phase` as the worker's report on `node`.
    pub(crate) fn progress(&mut self, node: ProgramId, phase: RunPhase) {
        self.worker_record
            .progress(self.open.document(), &self.library, node, phase);
    }

    /// Put `with` in place of `node_id` of `graph`, as the Replace dialog does.
    pub(crate) fn replace(&mut self, graph: GraphId, node_id: NodeId, with: Node) {
        let document = self.open.document();
        let plan = ReplacePlan::propose(document, graph, &self.library, node_id, with)
            .expect("the graph holds the node and resolves the new one");
        let mut queue = DocumentQueue::default();
        queue.push_graph(graph, plan.intent());
        let _ = self.open.drain_requests(&mut queue, &self.library);
    }

    /// The context over the main graph, from an [`AppCtx`] at its defaults.
    pub(crate) fn graph_ctx(&self) -> GraphCtx<'_> {
        self.graph_ctx_of(GraphId::Main)
    }

    pub(crate) fn graph_ctx_of(&self, graph: GraphId) -> GraphCtx<'_> {
        GraphCtx::of(self.doc_ctx(), graph)
    }

    pub(crate) fn doc_ctx(&self) -> DocCtx<'_> {
        let Self {
            open,
            library,
            worker_record,
            previews,
            shared,
            theme,
        } = self;
        let app = AppCtx::new(
            theme,
            library,
            worker_record,
            previews,
            shared,
            RunMode::default(),
            None,
        );
        DocCtx::new(app, open)
    }
}
