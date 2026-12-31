//! What holds back a transition of the document: a save ([`Waiting`]), or a file job ([`Awaited`]),
//! whose open lands as [`Unpacked`]. `crates/darkroom/AGENTS.md`, "The document", "An archive unpacks off the frame".

use std::path::PathBuf;

use crate::core::io::document;
use crate::gui::app::discard_dialog::PendingTransition;

/// What the preferences remember of a file once it is the open document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Remember {
    /// The document the next launch reopens, and the first of the recent ones.
    AsLast,
    /// The first of the recent ones alone: a file the command line named leaves the last document
    /// as it was, until a save of it.
    AsRecent,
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

/// What the document waits for a file job to do.
#[derive(Debug)]
pub(super) struct Awaited {
    pub(super) step: AwaitedStep,
    /// The open document's content revision as the step was asked. Its unsaved edits up to there
    /// were given up; one made since is asked about.
    pub(super) content_revision: u64,
    /// As [`Waiting::dont_ask_again`].
    pub(super) dont_ask_again: bool,
}

/// One at a time: a later one takes its place.
#[derive(Debug)]
pub(super) enum AwaitedStep {
    /// An archive is being unpacked, to take the document's place.
    Unpack { remember: Remember },
    /// The export a quit waits for is being written.
    Export,
    /// The archive is unpacked: it opens once the open edit handed over what is typed in it.
    Adopt(Box<Unpacked>),
    /// The export is written: the editor closes once the open edit handed over what is typed in it.
    Close,
}

impl Awaited {
    pub(super) const fn is_quit(&self) -> bool {
        matches!(self.step, AwaitedStep::Export | AwaitedStep::Close)
    }
}

/// A file read and unpacked, to become the open document.
#[derive(Debug)]
pub(super) struct Unpacked {
    pub(super) path: PathBuf,
    pub(super) loaded: document::LoadedFile,
    pub(super) remember: Remember,
}
