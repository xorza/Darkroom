//! The unsaved-changes prompt over a transition that would replace or discard the open document,
//! whose answer `App` applies ahead of the next record.

use palantir::{Checkbox, Configure, WidgetId};

use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton, part_wid};
use crate::gui::app::waiting::{PendingTransition, Waiting};
use crate::gui::frame::dialog_choice::{DialogChoice, DialogTick, DiscardChoice};
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};

const NAME: &str = "discard";

/// Record the prompt over this frame: whether `waiting` goes through, naming the document
/// `file_name` (`None` for one never saved).
///
/// The footer checkbox follows Windows task dialogs.
pub(super) fn record(waiting: &Waiting, ui: &mut Ui, theme: &Theme, file_name: Option<&str>) {
    let tail = prompt_tail(&waiting.transition);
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
            Checkbox::new(waiting.dont_ask_again)
                .id(dont_ask_wid())
                .label("Don't ask again")
                .show(ui)
                .on_change(ui, |on| UiAction::Tick(DialogTick::DontAskAgain(on)));
        },
    );
}

/// How the prompt finishes "Save changes to X before …?".
const fn prompt_tail(transition: &PendingTransition) -> &'static str {
    match transition {
        PendingTransition::Quit => "quitting",
        PendingTransition::New => "closing it",
        PendingTransition::OpenPicked
        | PendingTransition::OpenAt(_)
        | PendingTransition::Adopt(_) => "opening another document",
    }
}

fn dont_ask_wid() -> WidgetId {
    part_wid(NAME, "dont_ask_again")
}

#[cfg(test)]
mod tests {
    use crate::gui::ui_action::test_internals::{self, Harness};
    use std::path::PathBuf;

    use glam::UVec2;
    use palantir::ColorScheme;

    use super::*;
    use crate::gui::app::document_dialog::DocumentDialog;

    /// A tick is handed over and answers nothing, and the prompt shows what it holds.
    #[test]
    fn the_checkbox_holds_while_the_dialog_is_up() {
        let theme = Theme::new(ColorScheme::Dark);
        let mut dialog = DocumentDialog::Discard(Waiting::new(PendingTransition::Quit));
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
            let [UiAction::Tick(tick)] = actions[..] else {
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
        assert_eq!(prompt_tail(&picked), "opening another document");
        assert_eq!(prompt_tail(&handed), prompt_tail(&picked));

        // The other two stay distinct: a shared tail would misdescribe what the user is about to
        // lose the document to.
        assert_eq!(prompt_tail(&PendingTransition::Quit), "quitting");
        assert_eq!(prompt_tail(&PendingTransition::New), "closing it");
    }
}
