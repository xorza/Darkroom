//! The conflict prompt: the document's file is not the version this session read or wrote last.

use std::path::PathBuf;

use crate::gui::ui_action::Ui;

use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::gui::app::discard_dialog::PendingTransition;
use crate::gui::theme::Theme;

/// A save that found another version of the file at `path`, and wrote nothing.
#[derive(Debug)]
pub(super) struct ConflictPrompt {
    pub(super) path: PathBuf,
    /// What the save was for, which goes on once an answer saves the document.
    pub(super) then: Option<Waiting>,
}

/// A transition a save clears the way for.
#[derive(Debug)]
pub(super) struct Waiting {
    pub(super) transition: PendingTransition,
    /// Whether the transition, once it goes through, turns the unsaved-changes prompt off.
    pub(super) dont_ask_again: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConflictChoice {
    Cancel,
    Overwrite,
    /// The default, which keeps both versions.
    SaveAs,
}

impl ConflictPrompt {
    pub(super) fn record(&self, ui: &mut Ui, theme: &Theme) -> Option<ConflictChoice> {
        let name = self
            .path
            .file_name()
            .expect("a document's path names a file")
            .to_string_lossy();
        let title = ui.fmt(format_args!(
            "\u{201c}{name}\u{201d} changed on disk since it was opened"
        ));
        let button = |part, label, answer| DialogButton {
            part,
            label,
            answer,
        };
        ConfirmDialog {
            name: "conflict",
            title,
            note: "Overwrite puts your version in place of the one on disk. Save As keeps both.",
            dismissed: ConflictChoice::Cancel,
            buttons: &[
                button("cancel", "Cancel", ConflictChoice::Cancel),
                button("overwrite", "Overwrite", ConflictChoice::Overwrite),
                button("save_as", "Save As\u{2026}", ConflictChoice::SaveAs),
            ],
        }
        .show(ui, theme, |_| {}, |_| {})
    }
}
