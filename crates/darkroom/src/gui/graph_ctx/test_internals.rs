//! The fixture a test reads a graph back through: everything a [`GraphCtx`] composes, owned
//! together so one can be handed out from a `&mut` borrow. One level up from [`DocumentFixture`].

use palantir::ColorScheme;
use scenarium::{GraphId, Library, Node, NodeId, RunSummary};

use crate::core::document::internals::DocumentFixture;
use crate::core::document::item_id::ItemId;
use crate::core::edit::replace_plan;
use crate::core::open_document::OpenDocument;
use crate::core::preferences::Preferences;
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
    pub(crate) preferences: Preferences,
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
            preferences: Preferences::default(),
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

    /// Take in `summary` as the completed run of the document's nodes it names.
    pub(crate) fn complete(&mut self, summary: RunSummary) {
        self.worker_record.complete(
            self.open.document(),
            &self.library,
            summary,
            &mut StatusLog::default(),
        );
    }

    /// Put `with` in place of `node_id` of `graph`, as the Replace dialog does.
    pub(crate) fn replace(&mut self, graph: GraphId, node_id: NodeId, with: Node) {
        replace_plan::test_internals::replace(&mut self.open, &self.library, graph, node_id, with);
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
            preferences,
        } = self;
        let app = AppCtx {
            theme,
            library,
            worker_record,
            previews,
            shared,
            preferences,
            job: None,
        };
        DocCtx { app, open }
    }
}
