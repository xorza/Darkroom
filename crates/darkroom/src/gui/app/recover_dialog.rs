//! The recover prompt: what a crashed session left unsaved, one copy at a time, the newest first.

use palantir::WidgetId;

use crate::core::recovery::LeftBehind;
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton, part_wid};
use crate::gui::frame::dialog_choice::{DialogChoice, RecoverChoice};
use crate::gui::theme::Theme;
use crate::gui::ui_action::Ui;

const NAME: &str = "recover";

/// A copy not answered stays for the next launch.
#[derive(Debug)]
pub(super) struct RecoverPrompt {
    asked: LeftBehind,
    /// The oldest first, so the next is the last.
    rest: Vec<LeftBehind>,
}

impl RecoverPrompt {
    /// The question about `left`, the newest first; `None` when nothing is left.
    pub(super) fn new(mut left: Vec<LeftBehind>) -> Option<Self> {
        left.reverse();
        Some(Self {
            asked: left.pop()?,
            rest: left,
        })
    }

    /// The button a question gives the focus as it comes. The next one comes into a dialog that is
    /// open already, which gives it to none.
    pub(super) fn default_wid() -> WidgetId {
        part_wid(NAME, "restore")
    }

    pub(super) fn into_asked(self) -> LeftBehind {
        self.asked
    }

    /// Remove the copy asked about, and ask about the next.
    pub(super) fn discard(mut self) -> Option<Self> {
        self.asked.remove();
        Some(Self {
            asked: self.rest.pop()?,
            rest: self.rest,
        })
    }

    /// Record the prompt over this frame.
    pub(super) fn record(&self, ui: &mut Ui, theme: &Theme) {
        let title = match self.asked.file_name() {
            Some(name) => ui.intern_fmt(format_args!(
                "Darkroom closed with unsaved changes to \u{201c}{name}\u{201d}"
            )),
            None => ui.intern_fmt(format_args!(
                "Darkroom closed with unsaved changes to a new document"
            )),
        };
        let button = |part, label, answer| DialogButton {
            part,
            label,
            answer: DialogChoice::Recover(answer),
        };
        ConfirmDialog {
            name: NAME,
            title,
            note: "Restore opens them, still unsaved. Later asks again at the next start.",
            dismissed: DialogChoice::Recover(RecoverChoice::Later),
            buttons: &[
                button("later", "Later", RecoverChoice::Later),
                button("discard", "Discard", RecoverChoice::Discard),
                button("restore", "Restore", RecoverChoice::Restore),
            ],
        }
        .show(ui, theme, |_| {}, |_| {});
    }
}
