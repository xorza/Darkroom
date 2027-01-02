//! [`DocCtx`]: the frame's world and the open document, for the surfaces around the panes.
//!
//! # Decisions
//!
//! - **The window reads the document, a pane reads one graph.** `DocCtx` is what the surround and
//!   the dock take; `GraphCtx` adds one graph, its view and its instance path, each
//!   resolved once when the context is made, so every accessor stays a field read. Refused: one
//!   context that is both, which fixes "the graph" for the whole window; the camera on `GraphCtx`, which only the canvas reads, so
//!   the inspector and a command would name a display for it: it is on `CanvasCtx` and `DrawCtx`.
//! - **Each level is a field of the next**, so a reader says whose fact it reads, `ctx.app.theme`.
//!   Refused: a getter per field repeated at each level, which protects nothing; `Deref` from one
//!   level to the one above, which hides where a fact comes from.

use scenarium::GraphId;

use crate::core::document::Document;
use crate::core::open_document::OpenDocument;
use crate::gui::frame::app_ctx::AppCtx;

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
    pub(crate) app: AppCtx<'a>,
    /// The open document whole, content and file; the tab strip shows [`OpenDocument::is_dirty`].
    pub(crate) open: &'a OpenDocument,
}

impl<'a> DocCtx<'a> {
    pub(crate) const fn document(self) -> &'a Document {
        self.open.document()
    }

    /// The graph the window's commands act on.
    pub(crate) const fn active(self) -> GraphId {
        self.document().workspace().active()
    }
}
