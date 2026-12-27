//! The unsaved-changes guard: the transition that would replace or discard the open document,
//! held while its prompt is up, whose answer `App` applies right after the dialog records.

use palantir::Recording;
use std::path::PathBuf;

use crate::gui::ui_action::Ui;
use palantir::{Checkbox, Configure, WidgetId};

use crate::gui::app::awaited::Unpacked;
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton, part_wid};
use crate::gui::theme::Theme;

const NAME: &str = "discard";

/// The unsaved-changes prompt while it is up.
#[derive(Debug)]
pub(super) struct DiscardPrompt {
    pub(super) transition: PendingTransition,
}

impl DiscardPrompt {
    /// The prompt over this frame, naming the document `file_name` (`None` for one never saved),
    /// and the answer given this frame.
    ///
    /// The footer checkbox follows Windows task dialogs.
    pub(super) fn record(
        &self,
        ui: &mut Ui,
        theme: &Theme,
        file_name: Option<&str>,
    ) -> Option<DiscardOutcome> {
        let tail = self.transition.prompt_tail();
        let title = match file_name {
            Some(name) => ui.fmt(format_args!("Save changes to “{name}” before {tail}?")),
            None => ui.fmt(format_args!("Save changes before {tail}?")),
        };
        // The checkbox's own id keys its state, so the row is swept once the dialog closes and the
        // next open starts unchecked.
        let dont_ask_wid = dont_ask_wid();
        ui.with_state::<DontAskAgain, _>(dont_ask_wid, |ui, DontAskAgain(dont_ask_again)| {
            let choice = ConfirmDialog {
                name: NAME,
                title,
                note: "Your changes will be lost if you don't save them.",
                dismissed: DiscardChoice::Cancel,
                buttons: &[
                    DialogButton {
                        part: "discard",
                        label: "Don't Save",
                        answer: DiscardChoice::Discard,
                    },
                    DialogButton {
                        part: "cancel",
                        label: "Cancel",
                        answer: DiscardChoice::Cancel,
                    },
                    DialogButton {
                        part: "save",
                        label: "Save",
                        answer: DiscardChoice::Save,
                    },
                ],
            }
            .show(
                ui,
                theme,
                |_| {},
                |ui| {
                    Checkbox::new(&mut *dont_ask_again)
                        .id(dont_ask_wid)
                        .label("Don't ask again")
                        .show(ui);
                },
            )?;
            Some(DiscardOutcome {
                choice,
                dont_ask_again: *dont_ask_again,
            })
        })
    }
}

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
    Adopt(Box<Unpacked>),
}

impl PendingTransition {
    /// How the prompt finishes "Save changes to X before …?".
    const fn prompt_tail(&self) -> &'static str {
        match self {
            Self::Quit => "quitting",
            Self::New => "closing it",
            Self::OpenPicked | Self::OpenAt(_) | Self::Adopt(_) => "opening another document",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiscardChoice {
    /// Keep editing (Cancel button, Esc, or backdrop click).
    Cancel,
    /// Go ahead without saving.
    Discard,
    /// Save first, then go ahead.
    Save,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DiscardOutcome {
    pub(super) choice: DiscardChoice,
    /// The "Don't ask again" checkbox, honored only once the transition goes through: a cancelled
    /// save or file picker leaves the edits open, which the guard still protects.
    pub(super) dont_ask_again: bool,
}

/// The checkbox's row: a type of its own, so no other row a widget keeps at the checkbox's id can
/// share it.
#[derive(Default, Debug)]
struct DontAskAgain(bool);

fn dont_ask_wid() -> WidgetId {
    part_wid(NAME, "dont_ask_again")
}

#[cfg(test)]
mod tests {
    use crate::gui::ui_action::test_internals::{self, Harness};
    use glam::UVec2;
    use palantir::ColorScheme;
    use palantir::Key;

    use super::*;

    /// The checkbox keeps its tick while the dialog is up and reads out with the answer; the next
    /// open starts unchecked.
    #[test]
    fn the_checkbox_holds_while_the_dialog_is_up_and_resets_once_it_closes() {
        let theme = Theme::new(ColorScheme::Dark);
        let prompt = DiscardPrompt {
            transition: PendingTransition::Quit,
        };
        let mut h = test_internals::harness(UVec2::new(800, 600));
        let show = |h: &mut Harness| h.frame_value(|ui| prompt.record(ui, &theme, None));
        let answered = |choice, dont_ask_again| {
            Some(DiscardOutcome {
                choice,
                dont_ask_again,
            })
        };
        for _ in 0..2 {
            assert_eq!(show(&mut h), None);
        }
        h.click(dont_ask_wid());
        for _ in 0..2 {
            assert_eq!(show(&mut h), None, "the tick answers nothing");
        }
        h.key(Key::Escape);
        assert_eq!(show(&mut h), answered(DiscardChoice::Cancel, true));

        h.frame(|ui| {
            assert_eq!(
                ui.state::<DontAskAgain>(dont_ask_wid()).map(|row| row.0),
                Some(true),
                "still held this frame"
            );
        });
        h.frame(|ui| {
            assert_eq!(
                ui.state::<DontAskAgain>(dont_ask_wid()).map(|row| row.0),
                None,
                "a frame without the dialog swept its row"
            );
        });
        for _ in 0..2 {
            assert_eq!(show(&mut h), None);
        }
        h.key(Key::Enter);
        assert_eq!(
            show(&mut h),
            answered(DiscardChoice::Save, false),
            "Return saves, and the next open starts unchecked"
        );
    }

    /// A document Finder hands over is guarded exactly like one the user picked.
    #[test]
    fn an_externally_opened_document_prompts_like_a_picked_one() {
        let picked = PendingTransition::OpenPicked;
        let handed = PendingTransition::OpenAt(PathBuf::from("/tmp/scene.darkroom"));
        assert_eq!(picked.prompt_tail(), "opening another document");
        assert_eq!(handed.prompt_tail(), picked.prompt_tail());

        // The other two stay distinct: a shared tail would misdescribe what the user is about to
        // lose the document to.
        assert_eq!(PendingTransition::Quit.prompt_tail(), "quitting");
        assert_eq!(PendingTransition::New.prompt_tail(), "closing it");
    }
}
