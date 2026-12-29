//! The unsaved-changes guard: the transition that would replace or discard the open document,
//! held while its prompt is up, whose answer `App` applies ahead of the next record.

use std::path::PathBuf;

use palantir::{Checkbox, Configure, WidgetId};

use crate::gui::app::awaited::Unpacked;
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton, part_wid};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::dialog_choice::{DialogChoice, DialogTick, DiscardChoice};
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};

const NAME: &str = "discard";

/// The unsaved-changes prompt while it is up.
#[derive(Debug)]
pub(super) struct DiscardPrompt {
    pub(super) transition: PendingTransition,
    /// The "Don't ask again" checkbox, honored only once the transition goes through: a cancelled
    /// save or file picker leaves the edits open, which the guard still protects.
    pub(super) dont_ask_again: bool,
}

impl DiscardPrompt {
    pub(super) const fn new(transition: PendingTransition) -> Self {
        Self {
            transition,
            dont_ask_again: false,
        }
    }

    /// The prompt over this frame, naming the document `file_name` (`None` for one never saved).
    ///
    /// The footer checkbox follows Windows task dialogs.
    pub(super) fn record(&self, ui: &mut Ui, theme: &Theme, file_name: Option<&str>) {
        let tail = self.transition.prompt_tail();
        let title = match file_name {
            Some(name) => ui.intern_fmt(format_args!("Save changes to “{name}” before {tail}?")),
            None => ui.intern_fmt(format_args!("Save changes before {tail}?")),
        };
        let button = |part, label, answer| DialogButton {
            part,
            label,
            answer: DialogChoice::Discard(answer),
        };
        ConfirmDialog {
            name: NAME,
            title,
            note: "Your changes will be lost if you don't save them.",
            dismissed: DialogChoice::Discard(DiscardChoice::Cancel),
            buttons: &[
                button("discard", "Don't Save", DiscardChoice::Discard),
                button("cancel", "Cancel", DiscardChoice::Cancel),
                button("save", "Save", DiscardChoice::Save),
            ],
        }
        .show(
            ui,
            theme,
            |_| {},
            |ui| {
                Checkbox::new(self.dont_ask_again)
                    .id(dont_ask_wid())
                    .label("Don't ask again")
                    .show(ui)
                    .on_change(ui, |on| {
                        UiAction::App(AppCommand::Tick(DialogTick::DontAskAgain(on)))
                    });
            },
        );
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

fn dont_ask_wid() -> WidgetId {
    part_wid(NAME, "dont_ask_again")
}

#[cfg(test)]
mod tests {
    use crate::gui::ui_action::test_internals::{self, Harness};
    use glam::UVec2;
    use palantir::ColorScheme;

    use super::*;
    use crate::gui::app::document_dialog::DocumentDialog;

    /// A tick is handed over and answers nothing, and the prompt shows what it holds.
    #[test]
    fn the_checkbox_holds_while_the_dialog_is_up() {
        let theme = Theme::new(ColorScheme::Dark);
        let mut dialog = DocumentDialog::Discard(DiscardPrompt::new(PendingTransition::Quit));
        let mut h = test_internals::harness(UVec2::new(800, 600));
        let show = |h: &mut Harness, dialog: &DocumentDialog| {
            h.frame(|ui| dialog.record(ui, &theme, None));
        };
        show(&mut h, &dialog);
        for on in [true, false] {
            show(&mut h, &dialog);
            h.click(dont_ask_wid());
            show(&mut h, &dialog);
            let actions = h.take_actions();
            let [UiAction::App(AppCommand::Tick(tick))] = actions[..] else {
                panic!("one tick, no answer: {actions:?}");
            };
            assert_eq!(tick, DialogTick::DontAskAgain(on));
            dialog.tick(tick);
        }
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
