//! [`DocCtx`]: the frame's world and the open document, for the surfaces around the panes.
//!
//! # Decisions
//!
//! - **The window reads the document, a pane reads one graph.** `DocCtx` is what the surround and
//!   the dock take; `GraphCtx` adds one graph, its view, its instance path and its camera, each
//!   resolved once when the context is made, so every accessor stays a field read. Refused: one
//!   context that is both, which fixes "the graph" for the whole window.

use scenarium::{GraphId, Library};

use crate::core::document::Document;
use crate::core::io::document::file_jobs::JobStatus;
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::open_document::OpenDocument;
use crate::core::shared_library::SharedLibrary;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::state::run_state::RunState;
use crate::gui::theme::Theme;

/// The frame's world and the open document it shows: what the top bar, the notes, the tab strip and
/// dock read, and what each graph pane's [`GraphCtx`](crate::gui::graph_ctx::GraphCtx) narrows to
/// one graph. `Copy`.
///
/// It takes the [`OpenDocument`] rather than the bare [`Document`] because the window also shows
/// the unsaved-changes flag, a fact about the document and the file behind it. Read-only, so
/// nothing here reaches the edit history.
///
/// Composed per phase, never per frame: the session drains the frame's requests into the document
/// between phases and needs it exclusively.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DocCtx<'a> {
    app: AppCtx<'a>,
    open: &'a OpenDocument,
}

impl<'a> DocCtx<'a> {
    pub(crate) const fn new(app: AppCtx<'a>, open: &'a OpenDocument) -> Self {
        Self { app, open }
    }

    /// The open document whole, content and file; the tab strip shows [`OpenDocument::is_dirty`].
    pub(crate) const fn open(self) -> &'a OpenDocument {
        self.open
    }

    pub(crate) const fn document(self) -> &'a Document {
        self.open.document()
    }

    /// The graph the window's commands act on.
    pub(crate) const fn active(self) -> GraphId {
        self.document().active()
    }

    pub(crate) const fn theme(self) -> &'a Theme {
        self.app.theme()
    }

    pub(crate) const fn library(self) -> &'a Library {
        self.app.library()
    }

    pub(crate) const fn run_state(self) -> &'a RunState {
        self.app.run_state()
    }

    pub(crate) const fn shared(self) -> &'a SharedLibrary {
        self.app.shared()
    }

    pub(crate) const fn run_mode(self) -> RunMode {
        self.app.run_mode()
    }

    pub(crate) const fn job(self) -> Option<JobStatus> {
        self.app.job()
    }
}
