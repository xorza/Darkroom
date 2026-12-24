//! [`Opening`]: the open an archive's unpack holds back, and [`Unpacked`], what it lands as.
//! `crates/darkroom/AGENTS.md`, "The document", "An archive unpacks off the frame".

use std::path::PathBuf;

use crate::core::io::document;

/// What the preferences remember of a file once it is the open document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Remember {
    /// The document the next launch reopens, and the first of the recent ones.
    AsLast,
    /// The first of the recent ones alone: a file the command line named leaves the last document
    /// as it was, until a save of it.
    AsRecent,
}

/// An open whose file is being unpacked, beside the document it will replace.
#[derive(Debug)]
pub(super) struct Opening {
    pub(super) remember: Remember,
    /// The open document's content revision as the open was asked. Its unsaved edits up to there
    /// were given up; one made since is asked about.
    pub(super) content_revision: u64,
    /// As [`Waiting::dont_ask_again`](crate::gui::app::conflict_dialog::Waiting::dont_ask_again).
    pub(super) dont_ask_again: bool,
}

/// A file read and unpacked, to become the open document.
#[derive(Debug)]
pub(super) struct Unpacked {
    pub(super) path: PathBuf,
    pub(super) loaded: document::Loaded,
    pub(super) remember: Remember,
}
