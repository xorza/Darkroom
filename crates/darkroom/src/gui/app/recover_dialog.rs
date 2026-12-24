//! The recover prompt: what a crashed session left unsaved, one copy at a time, the newest first.

use palantir::{Ui, WidgetId};

use crate::core::io::recovery::LeftBehind;
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::gui::theme::Theme;

/// A copy not answered stays for the next launch.
#[derive(Debug)]
pub(super) struct RecoverPrompt {
    asked: LeftBehind,
    /// The oldest first, so the next is the last.
    rest: Vec<LeftBehind>,
    /// Whether the last question's button still holds the focus.
    refocus: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecoverChoice {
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

    pub(super) fn into_asked(self) -> LeftBehind {
        self.asked
    }

    /// Remove the copy asked about, and ask about the next.
    pub(super) fn discard(mut self) -> Option<Self> {
        self.asked.remove();
        Some(Self {
            asked: self.rest.pop()?,
            rest: self.rest,
            refocus: true,
        })
    }

    pub(super) fn record(&mut self, ui: &mut Ui, theme: &Theme) -> Option<RecoverChoice> {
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
            ui.set_focus(button_wid("restore"));
        }
        let button = |part, label, answer| DialogButton {
            wid: button_wid(part),
            label,
            answer,
        };
        ConfirmDialog {
            name: "recover",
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

pub(super) fn button_wid(part: &'static str) -> WidgetId {
    WidgetId::from_hash(("darkroom.recover", part))
}
