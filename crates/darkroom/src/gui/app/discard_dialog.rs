//! The unsaved-changes guard: the transition that would replace or discard the open document,
//! held while its prompt is up, whose answer `App` applies right after the dialog records.

use std::path::PathBuf;

use palantir::{Checkbox, Configure, Ui, WidgetId};

use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::gui::theme::Theme;

const NAME: &str = "discard";

/// The unsaved-changes prompt while it is up, and the transition it holds.
#[derive(Debug)]
pub(super) struct DiscardPrompt {
    pub(super) transition: PendingTransition,
}

impl DiscardPrompt {
    /// The prompt over this frame, naming the document `file_name` (`None` for one never saved),
    /// and the answer given this frame. It keeps the window open against its close button.
    ///
    /// The footer checkbox follows Windows task dialogs.
    pub(super) fn record(
        &self,
        ui: &mut Ui,
        theme: &Theme,
        file_name: Option<&str>,
    ) -> Option<DiscardOutcome> {
        if ui.close_requested() {
            ui.keep_open();
        }
        let tail = self.transition.prompt_tail();
        let title = match file_name {
            Some(name) => ui.fmt(format_args!("Save changes to “{name}” before {tail}?")),
            None => ui.fmt(format_args!("Save changes before {tail}?")),
        };
        // The checkbox's own id keys its state, so the row is swept once the dialog closes and the
        // next open starts unchecked.
        let dont_ask_id = dont_ask_wid();
        ui.with_state::<DontAskAgain, _>(dont_ask_id, |ui, DontAskAgain(dont_ask_again)| {
            let choice = ConfirmDialog {
                name: NAME,
                title,
                note: "Your changes will be lost if you don't save them.",
                dismissed: DiscardChoice::Cancel,
                buttons: &[
                    DialogButton {
                        wid: discard_wid(),
                        label: "Don't Save",
                        answer: DiscardChoice::Discard,
                    },
                    DialogButton {
                        wid: cancel_wid(),
                        label: "Cancel",
                        answer: DiscardChoice::Cancel,
                    },
                    DialogButton {
                        wid: save_wid(),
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
                        .id(dont_ask_id)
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
/// (Finder, via [`crate::platform`]), which is why this is not `Copy`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PendingTransition {
    Quit,
    New,
    OpenPicked,
    OpenAt(PathBuf),
}

impl PendingTransition {
    /// How the prompt finishes "Save changes to X before …?".
    const fn prompt_tail(&self) -> &'static str {
        match self {
            Self::Quit => "quitting",
            Self::New => "closing it",
            Self::OpenPicked | Self::OpenAt(_) => "opening another document",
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
    /// "Don't ask again" checkbox state, honored only once the transition goes through: a `Cancel`
    /// or a cancelled `Save` leaves the preference untouched.
    pub(super) dont_ask_again: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DiscardResolution {
    pub(super) proceed: bool,
    pub(super) silence_prompt: bool,
}

impl DiscardOutcome {
    /// Resolve the answer against whether the document is still dirty after any save it asked
    /// for. A `Save` that was cancelled or failed neither proceeds nor silences: silencing would
    /// disable the guard on the strength of a save that never happened.
    pub(super) const fn resolve(self, still_dirty: bool) -> DiscardResolution {
        let proceed = match self.choice {
            DiscardChoice::Cancel => false,
            DiscardChoice::Discard => true,
            DiscardChoice::Save => !still_dirty,
        };
        DiscardResolution {
            proceed,
            silence_prompt: proceed && self.dont_ask_again,
        }
    }
}

/// The checkbox's row: a type of its own, so no other row a widget keeps at the checkbox's id can
/// share it.
#[derive(Default, Debug)]
struct DontAskAgain(bool);

fn dont_ask_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.discard_dialog.dont_ask_again")
}

fn save_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.discard_dialog.save")
}

fn discard_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.discard_dialog.discard")
}

fn cancel_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.discard_dialog.cancel")
}

#[cfg(test)]
mod tests {
    use glam::UVec2;
    use palantir::ColorScheme;
    use palantir::Harness;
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
        let mut h = Harness::new(UVec2::new(800, 600));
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

    fn answer(choice: DiscardChoice, dont_ask_again: bool) -> DiscardOutcome {
        DiscardOutcome {
            choice,
            dont_ask_again,
        }
    }

    fn resolution(proceed: bool, silence_prompt: bool) -> DiscardResolution {
        DiscardResolution {
            proceed,
            silence_prompt,
        }
    }

    #[test]
    fn only_a_transition_that_goes_through_can_silence_the_prompt() {
        // "Don't ask again" persists only once the transition goes through: persisted before the
        // save, a cancelled Save As would leave the document dirty with the guard off.
        assert_eq!(
            answer(DiscardChoice::Save, true).resolve(true),
            resolution(false, false),
            "a cancelled or failed save abandons the transition and keeps the guard"
        );
        assert_eq!(
            answer(DiscardChoice::Save, true).resolve(false),
            resolution(true, true),
            "a save that stuck proceeds and honors the checkbox"
        );

        // Discard never saves, so dirtiness can't change its answer.
        for still_dirty in [true, false] {
            assert_eq!(
                answer(DiscardChoice::Discard, true).resolve(still_dirty),
                resolution(true, true),
                "discard proceeds regardless of dirtiness ({still_dirty})"
            );
        }

        // A cancel neither proceeds nor touches the preference.
        for dont_ask_again in [true, false] {
            assert_eq!(
                answer(DiscardChoice::Cancel, dont_ask_again).resolve(true),
                resolution(false, false),
                "a cancel with dont_ask_again={dont_ask_again} changes nothing"
            );
        }

        // An unchecked box proceeds without disabling anything; the two effects are independent.
        assert_eq!(
            answer(DiscardChoice::Discard, false).resolve(false),
            resolution(true, false)
        );
    }
}
