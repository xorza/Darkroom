//! [`DialogChoice`]: what a dialog over the document is answered, and [`DialogTick`], what is
//! checked in it before that.

/// A button of a dialog, or its Esc and a press outside, by the question it answers: one the shell
/// no longer asks is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DialogChoice {
    Discard(DiscardChoice),
    Conflict(ConflictChoice),
    Export(ExportChoice),
    Replace(ReplaceChoice),
    Recover(RecoverChoice),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiscardChoice {
    /// Keep editing.
    Cancel,
    /// Go ahead without saving.
    Discard,
    /// Save first, then go ahead.
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConflictChoice {
    Cancel,
    Overwrite,
    /// The default, which keeps both versions.
    SaveAs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportChoice {
    Cancel,
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplaceChoice {
    Cancel,
    Replace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecoverChoice {
    /// Ask again at the next launch.
    Later,
    /// Remove the copy, and ask about the next.
    Discard,
    /// The default, which loses nothing.
    Restore,
}

/// A checkbox of a dialog, which holds it for the answer. As with an answer, one of a dialog that is
/// gone is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DialogTick {
    /// The discard prompt's "Don't ask again".
    DontAskAgain(bool),
    /// Whether the export carries the file of its path `idx`.
    Bundle { idx: usize, on: bool },
}
