//! [`Awaited`]: the open or the quit a file job holds back, and [`Unpacked`], what an open lands
//! as. `crates/darkroom/AGENTS.md`, "The document", "An archive unpacks off the frame".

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

/// What the document waits for a file job to do.
#[derive(Debug)]
pub(super) struct Awaited {
    pub(super) step: AwaitedStep,
    /// The open document's content revision as the step was asked. Its unsaved edits up to there
    /// were given up; one made since is asked about.
    pub(super) content_revision: u64,
    /// As [`Waiting::dont_ask_again`](crate::gui::app::conflict_dialog::Waiting::dont_ask_again).
    pub(super) dont_ask_again: bool,
}

/// One at a time: a later one takes its place.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AwaitedStep {
    /// The archive at `path` is being unpacked, to take the document's place.
    Open { path: PathBuf, remember: Remember },
    /// The editor closes once the export is written.
    Quit,
}

impl Awaited {
    pub(super) fn is_quit(&self) -> bool {
        self.step == AwaitedStep::Quit
    }
}

/// A file read and unpacked, to become the open document.
#[derive(Debug)]
pub(super) struct Unpacked {
    pub(super) path: PathBuf,
    pub(super) loaded: document::LoadedFile,
    pub(super) remember: Remember,
}
