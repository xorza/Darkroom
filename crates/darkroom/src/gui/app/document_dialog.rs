//! [`DocumentDialog`]: the dialog over the open document.

use crate::gui::ui_action::Ui;

use crate::gui::app::conflict_dialog::ConflictPrompt;
use crate::gui::app::discard_dialog::DiscardPrompt;
use crate::gui::app::export_dialog::ExportDialog;
use crate::gui::app::replace_dialog::ReplaceDialog;
use crate::gui::frame::dialog_choice::DialogTick;
use crate::gui::theme::Theme;

/// The dialog over the open document: one at a time, held by its
/// [`Session`](crate::gui::app::session::Session), so gone with the document it asks about, and a
/// newer one replaces it.
///
/// Refused: a field each on `App`, reset as a document is adopted, which the next dialog forgets
/// again and which let an export outlive its document.
#[derive(Debug)]
pub(super) enum DocumentDialog {
    Discard(DiscardPrompt),
    /// The file changed on disk since it was opened.
    Conflict(ConflictPrompt),
    Export(ExportDialog),
    Replace(ReplaceDialog),
}

impl DocumentDialog {
    /// Record the dialog over this frame, a prompt about unsaved edits naming the document
    /// `file_name`, `None` for one never saved.
    pub(super) fn record(&self, ui: &mut Ui, theme: &Theme, file_name: Option<&str>) {
        match self {
            Self::Discard(prompt) => prompt.record(ui, theme, file_name),
            Self::Conflict(prompt) => prompt.record(ui, theme),
            Self::Export(dialog) => dialog.record(ui, theme),
            Self::Replace(dialog) => dialog.record(ui, theme),
        }
    }

    /// Hold `tick` for the answer, where it is this dialog's.
    pub(super) fn tick(&mut self, tick: DialogTick) {
        match (self, tick) {
            (Self::Discard(prompt), DialogTick::DontAskAgain(on)) => {
                prompt.waiting.dont_ask_again = on;
            }
            (Self::Export(dialog), DialogTick::Bundle { idx, on }) => dialog.bundle(idx, on),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::gui::ui_action::UiAction;
    use crate::gui::ui_action::test_internals::{self, Harness};
    use glam::UVec2;
    use palantir::{ColorScheme, Key};
    use scenarium::{Compound, CompoundId, GraphId, Interface, Library, Node, NodeId, NodeRemap};

    use crate::core::document::Document;
    use crate::core::document::internals::insert_compound;
    use crate::core::edit::replace_plan::ReplacePlan;
    use crate::gui::app::conflict_dialog::ConflictPrompt;
    use crate::gui::app::discard_dialog::{DiscardPrompt, PendingTransition};
    use crate::gui::app::document_dialog::DocumentDialog;
    use crate::gui::app::export_dialog::ExportDialog;
    use crate::gui::app::replace_dialog::ReplaceDialog;
    use crate::gui::frame::app_command::AppCommand;
    use crate::gui::frame::dialog_choice::{
        ConflictChoice, DialogChoice, DiscardChoice, ExportChoice, ReplaceChoice,
    };
    use crate::gui::theme::Theme;

    fn dialogs() -> [DocumentDialog; 4] {
        let compound = CompoundId::from_u128(1);
        let mut document = Document::default();
        insert_compound(
            &mut document,
            compound,
            Compound::new("Calibrate", Interface::default()),
        );
        [
            DocumentDialog::Discard(DiscardPrompt::new(PendingTransition::Quit)),
            DocumentDialog::Conflict(ConflictPrompt {
                path: PathBuf::from("/p/a.darkroom"),
                then: None,
            }),
            DocumentDialog::Export(ExportDialog::new(&document, compound, &Library::default())),
            DocumentDialog::Replace(ReplaceDialog::new(ReplacePlan {
                graph: GraphId::Main,
                node_id: NodeId::from_u128(1),
                with: Node::instance(compound),
                remap: NodeRemap::default(),
                from_name: "Denoise".to_owned(),
                to_name: "Median".to_owned(),
                ports: Vec::new(),
            })),
        ]
    }

    /// Return gives the answer that loses nothing, and Esc the one that changes nothing.
    #[test]
    fn return_takes_the_default_and_escape_dismisses() {
        let theme = Theme::new(ColorScheme::Dark);
        let defaults = [
            DialogChoice::Discard(DiscardChoice::Save),
            DialogChoice::Conflict(ConflictChoice::SaveAs),
            DialogChoice::Export(ExportChoice::Export),
            DialogChoice::Replace(ReplaceChoice::Replace),
        ];
        let dismissals = [
            DialogChoice::Discard(DiscardChoice::Cancel),
            DialogChoice::Conflict(ConflictChoice::Cancel),
            DialogChoice::Export(ExportChoice::Cancel),
            DialogChoice::Replace(ReplaceChoice::Cancel),
        ];
        for (key, answers) in [(Key::Enter, defaults), (Key::Escape, dismissals)] {
            for (dialog, expected) in dialogs().into_iter().zip(answers) {
                let mut h = test_internals::harness(UVec2::new(1200, 800));
                let frame = |h: &mut Harness| h.frame(|ui| dialog.record(ui, &theme, None));
                frame(&mut h);
                frame(&mut h);
                assert!(h.take_actions().is_empty(), "answered with no input");
                h.key(key);
                frame(&mut h);
                let actions = h.take_actions();
                let [UiAction::App(AppCommand::Answer(answer))] = actions[..] else {
                    panic!("{key:?} answers {expected:?} once: {actions:?}");
                };
                assert_eq!(answer, expected);
            }
        }
    }
}
