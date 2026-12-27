//! The recover prompt: what a crashed session left unsaved, one copy at a time, the newest first.

use crate::gui::ui_action::Ui;

use crate::core::recovery::LeftBehind;
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton, part_wid};
use crate::gui::theme::Theme;

const NAME: &str = "recover";

/// A copy not answered stays for the next launch.
#[derive(Debug)]
pub(super) struct RecoverPrompt {
    asked: LeftBehind,
    /// The oldest first, so the next is the last.
    rest: Vec<LeftBehind>,
    /// Whether the last question's button still holds the focus.
    refocus: bool,
}

/// A prompt after one frame of it.
#[derive(Debug)]
pub(super) enum RecoverStep {
    Up(RecoverPrompt),
    /// Nothing more is asked: what was not answered waits for the next launch.
    Later,
    Restore(LeftBehind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecoverChoice {
    Later,
    Discard,
    /// The default, which loses nothing.
    Restore,
}

impl RecoverPrompt {
    /// The question about `left`, the newest first; `None` when nothing is left.
    pub(super) fn new(mut left: Vec<LeftBehind>) -> Option<Self> {
        left.reverse();
        Some(Self {
            asked: left.pop()?,
            rest: left,
            refocus: false,
        })
    }

    /// Remove the copy asked about, and ask about the next.
    fn discard(mut self) -> Option<Self> {
        self.asked.remove();
        Some(Self {
            asked: self.rest.pop()?,
            rest: self.rest,
            refocus: true,
        })
    }

    /// Record the prompt over this frame. A Discard goes on to the next copy.
    pub(super) fn record(mut self, ui: &mut Ui, theme: &Theme) -> RecoverStep {
        match self.show(ui, theme) {
            None => RecoverStep::Up(self),
            Some(RecoverChoice::Later) => RecoverStep::Later,
            Some(RecoverChoice::Discard) => self.discard().map_or(RecoverStep::Later, |next| {
                ui.request_repaint();
                RecoverStep::Up(next)
            }),
            Some(RecoverChoice::Restore) => RecoverStep::Restore(self.asked),
        }
    }

    fn show(&mut self, ui: &mut Ui, theme: &Theme) -> Option<RecoverChoice> {
        let title = match self.asked.file_name() {
            Some(name) => ui.fmt(format_args!(
                "Darkroom closed with unsaved changes to \u{201c}{name}\u{201d}"
            )),
            None => ui.fmt(format_args!(
                "Darkroom closed with unsaved changes to a new document"
            )),
        };
        // The dialog never closed between the two, so it gives the focus to no button itself.
        if std::mem::take(&mut self.refocus) {
            ui.set_focus(part_wid(NAME, "restore"));
        }
        let button = |part, label, answer| DialogButton {
            part,
            label,
            answer,
        };
        ConfirmDialog {
            name: NAME,
            title,
            note: "Restore opens them, still unsaved. Later asks again at the next start.",
            dismissed: RecoverChoice::Later,
            buttons: &[
                button("later", "Later", RecoverChoice::Later),
                button("discard", "Discard", RecoverChoice::Discard),
                button("restore", "Restore", RecoverChoice::Restore),
            ],
        }
        .show(ui, theme, |_| {}, |_| {})
    }
}
