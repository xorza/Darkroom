//! What holds back a transition of the document: the question about unsaved edits or a save
//! ([`Waiting`]), then the export or the open edit ([`Awaited`]). `crates/darkroom/AGENTS.md`, "The
//! document", "An archive unpacks off the frame".

use std::path::PathBuf;

use crate::core::document_file::LoadedFile;
use crate::core::document_file::file_jobs::Remember;

/// A transition that replaces or discards the open document, held while the prompt is up, then
/// carried out or dropped by the answer.
///
/// [`Self::OpenPicked`] runs the file dialog after the prompt clears, so a cancelled prompt leaves
/// no file chosen for nothing; [`Self::OpenAt`] holds a path handed in from outside the editor
/// (Finder, via [`crate::platform`]); [`Self::Adopt`] holds an archive that was unpacked while the
/// open document took an edit.
#[derive(Debug)]
pub(super) enum PendingTransition {
    Quit,
    New,
    OpenPicked,
    OpenAt(PathBuf),
    Adopt(Unpacked),
}

/// A transition that something holds back: the question about unsaved edits, or a save.
#[derive(Debug)]
pub(super) struct Waiting {
    pub(super) transition: PendingTransition,
    /// Whether the transition turns the unsaved-changes prompt off, honored only once it goes
    /// through: a cancelled save or file picker leaves the edits open, which the guard still protects.
    pub(super) dont_ask_again: bool,
}

impl Waiting {
    pub(super) const fn new(transition: PendingTransition) -> Self {
        Self {
            transition,
            dont_ask_again: false,
        }
    }
}

/// A transition past its question, which waits for the export that runs or, as its job landed, for
/// the open edit to hand over what is typed in it. One at a time: a later one takes its place.
#[derive(Debug)]
pub(super) struct Awaited {
    pub(super) waiting: Waiting,
    /// The open document's content revision as the transition was asked. Its unsaved edits up to
    /// there were given up; one made since is asked about.
    pub(super) content_revision: u64,
}

impl Awaited {
    pub(super) const fn is_quit(&self) -> bool {
        matches!(self.waiting.transition, PendingTransition::Quit)
    }
}

/// A file read and unpacked, to become the open document.
#[derive(Debug)]
pub(super) struct Unpacked {
    /// Boxed: it holds a whole document, and most transitions none.
    pub(super) loaded: Box<LoadedFile>,
    pub(super) remember: Remember,
}
