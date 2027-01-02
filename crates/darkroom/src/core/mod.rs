//! The frontend-agnostic engine: the document model, the edit pipeline and the evaluation worker.
//! The GUI (`crate::gui`) consumes it; this layer never imports from it.
//!
//! It renders nothing, but stores palantir's data types because the document and the preferences
//! save them: the pane arrangement ([`palantir::DockState`], edited through
//! [`palantir::DockOperation`]), the viewer's [`palantir::ImageFilter`] and the interface
//! `UserScale`.

pub(crate) mod clip;
pub(crate) mod document;
pub(crate) mod document_file;
pub(crate) mod edit;
pub(crate) mod off_frame;
pub(crate) mod open_document;
pub(crate) mod preferences;
pub(crate) mod preview_func;
pub(crate) mod recovery;
pub(crate) mod runtime_host;
pub(crate) mod runtime_library;
pub(crate) mod shared_library;
pub(crate) mod status_log;
pub(crate) mod view_tap;
pub(crate) mod wake;
pub(crate) mod worker_bridge;
pub(crate) mod worker_outbox;
pub(crate) mod worker_record;
