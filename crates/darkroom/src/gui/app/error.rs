//! Why a dialog's pick could not become an edit, why an image of the window went nowhere, and
//! why a driver's open left the editor as it was.

use std::io;
use std::path::PathBuf;

use palantir::ScreenshotError;

/// A picked path that is not valid Unicode: a node's path input holds a `String`, and a lossy
/// conversion would name a file that does not exist.
#[derive(Debug, thiserror::Error)]
#[error("{} is not valid Unicode, so a node input cannot hold it", .0.display())]
pub(super) struct NonUnicodePath(pub(super) PathBuf);

/// An image of the window that could not reach its target.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ViewCaptureError {
    #[error("the window took no image to copy or save")]
    Refused(#[source] ScreenshotError),
    #[error("saving the view to {} failed", .path.display())]
    Save {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Why a driver's open, or its new document, left the editor as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DrivenOpenError {
    /// The open document, at `document` or unsaved, has edits the open would discard.
    #[error(
        "{} has unsaved edits, which an open would discard; save them or undo them first",
        .document
            .as_ref()
            .map_or_else(|| "the new document".into(), |path| path.display().to_string())
    )]
    Unsaved { document: Option<PathBuf> },
    /// The file at `path` did not load; `line` is what the editor says of it, which names why.
    #[error("the editor did not open {}: {line}", .path.display())]
    NotOpened { path: PathBuf, line: String },
}
