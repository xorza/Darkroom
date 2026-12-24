//! The fixture a test reads a graph back through: everything a [`GraphCtx`] composes, owned
//! together so one can be handed out from a `&mut` borrow. One level up from [`DocumentFixture`].

use palantir::ColorScheme;
use palantir::Display;
use scenarium::{GraphId, Library, NodeId};

use crate::core::document::internals::{self, DocumentFixture};
use crate::core::document::item_id::ItemId;
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::open_document::OpenDocument;
use crate::core::shared_library::SharedLibrary;
use crate::core::wake;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::state::run_state::RunState;
use crate::gui::theme::Theme;

/// An [`OpenDocument`], which is what a [`GraphCtx`] takes, and the theme, library and run a
/// context resolves it against. It starts saved; a test about the unsaved-changes dot sets
/// [`OpenDocument::is_dirty`] on it.
#[derive(Debug)]
pub(crate) struct GraphCtxFixture {
    pub(crate) open: OpenDocument,
    pub(crate) library: Library,
    pub(crate) run_state: RunState,
    pub(crate) shared: SharedLibrary,
    pub(crate) theme: Theme,
}

impl Default for GraphCtxFixture {
    fn default() -> Self {
        Self {
            open: OpenDocument::default(),
            library: Library::default(),
            run_state: RunState::new(wake::internals::noop()),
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

    /// [`Self::graph_ctx_on`] the default display, for a test that reads the context outside a
    /// frame.
    pub(crate) fn graph_ctx(&self) -> GraphCtx<'_> {
        self.graph_ctx_on(Display::default())
    }

    /// The context over the main graph on `display`, from an [`AppCtx`] at its defaults.
    pub(crate) fn graph_ctx_on(&self, display: Display) -> GraphCtx<'_> {
        self.graph_ctx_of(GraphId::Main, display)
    }

    pub(crate) fn graph_ctx_of(&self, graph: GraphId, display: Display) -> GraphCtx<'_> {
        let Self {
            open,
            library,
            run_state,
            shared,
            theme,
        } = self;
        let app = AppCtx::new(theme, library, run_state, shared, RunMode::default(), None);
        GraphCtx::of(DocCtx::new(app, open), graph, display)
    }
}
