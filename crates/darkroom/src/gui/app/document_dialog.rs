//! [`DocumentDialog`]: the dialog over the open document.

use crate::gui::ui_action::Ui;

use crate::core::edit::replace_plan::ReplacePlan;
use crate::gui::app::conflict_dialog::{ConflictChoice, ConflictPrompt};
use crate::gui::app::discard_dialog::{DiscardOutcome, DiscardPrompt, PendingTransition};
use crate::gui::app::export_dialog::{ExportChoice, ExportDialog};
use crate::gui::app::replace_dialog::{ReplaceChoice, ReplaceDialog};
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

/// A dialog after one frame of it.
#[derive(Debug)]
pub(super) enum DialogStep {
    Up(DocumentDialog),
    Answered(DocumentAnswer),
}

/// What an answer asks for, with what its dialog held.
#[derive(Debug)]
pub(super) enum DocumentAnswer {
    /// Nothing: a Cancel, Esc or a press outside.
    Dismissed,
    Discard {
        transition: PendingTransition,
        outcome: DiscardOutcome,
    },
    Overwrite(ConflictPrompt),
    SaveAs(ConflictPrompt),
    Export(ExportDialog),
    Replace(ReplacePlan),
}

impl DocumentDialog {
    /// Record the dialog over this frame, a prompt about unsaved edits naming the document
    /// `file_name`, `None` for one never saved.
    pub(super) fn record(self, ui: &mut Ui, theme: &Theme, file_name: Option<&str>) -> DialogStep {
        let answer = match self {
            Self::Discard(prompt) => match prompt.record(ui, theme, file_name) {
                None => return DialogStep::Up(Self::Discard(prompt)),
                Some(outcome) => DocumentAnswer::Discard {
                    transition: prompt.transition,
                    outcome,
                },
            },
            Self::Conflict(prompt) => match prompt.record(ui, theme) {
                None => return DialogStep::Up(Self::Conflict(prompt)),
                Some(ConflictChoice::Cancel) => DocumentAnswer::Dismissed,
                Some(ConflictChoice::Overwrite) => DocumentAnswer::Overwrite(prompt),
                Some(ConflictChoice::SaveAs) => DocumentAnswer::SaveAs(prompt),
            },
            Self::Export(mut dialog) => match dialog.record(ui, theme) {
                None => return DialogStep::Up(Self::Export(dialog)),
                Some(ExportChoice::Cancel) => DocumentAnswer::Dismissed,
                Some(ExportChoice::Export) => DocumentAnswer::Export(dialog),
            },
            Self::Replace(dialog) => match dialog.record(ui, theme) {
                None => return DialogStep::Up(Self::Replace(dialog)),
                Some(ReplaceChoice::Cancel) => DocumentAnswer::Dismissed,
                Some(ReplaceChoice::Replace) => DocumentAnswer::Replace(dialog.into_plan()),
            },
        };
        DialogStep::Answered(answer)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::gui::ui_action::test_internals;
    use glam::UVec2;
    use palantir::{ColorScheme, Key};
    use scenarium::{Compound, CompoundId, GraphId, Interface, Library, Node, NodeId, NodeRemap};

    use crate::core::document::Document;
    use crate::core::document::internals::insert_compound;
    use crate::core::edit::replace_plan::ReplacePlan;
    use crate::gui::app::conflict_dialog::ConflictPrompt;
    use crate::gui::app::discard_dialog::{DiscardChoice, DiscardPrompt, PendingTransition};
    use crate::gui::app::document_dialog::{DialogStep, DocumentAnswer, DocumentDialog};
    use crate::gui::app::export_dialog::ExportDialog;
    use crate::gui::app::replace_dialog::ReplaceDialog;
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
            DocumentDialog::Discard(DiscardPrompt {
                transition: PendingTransition::Quit,
            }),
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

    fn name(answer: &DocumentAnswer) -> &'static str {
        match answer {
            DocumentAnswer::Dismissed => "dismissed",
            DocumentAnswer::Discard { outcome, .. } => match outcome.choice {
                DiscardChoice::Cancel => "dismissed",
                DiscardChoice::Discard => "discard",
                DiscardChoice::Save => "save",
            },
            DocumentAnswer::Overwrite(_) => "overwrite",
            DocumentAnswer::SaveAs(_) => "save as",
            DocumentAnswer::Export(_) => "export",
            DocumentAnswer::Replace(_) => "replace",
        }
    }

    /// Each dialog stays up until an answer. Return gives the one that loses nothing, and Esc
    /// none.
    #[test]
    fn return_takes_the_default_and_escape_dismisses() {
        let theme = Theme::new(ColorScheme::Dark);
        for (key, answers) in [
            (Key::Enter, ["save", "save as", "export", "replace"]),
            (Key::Escape, ["dismissed"; 4]),
        ] {
            for (dialog, expected) in dialogs().into_iter().zip(answers) {
                let mut h = test_internals::harness(UVec2::new(1200, 800));
                let mut step = DialogStep::Up(dialog);
                for pressed in [false, false, true] {
                    if pressed {
                        h.key(key);
                    }
                    let DialogStep::Up(dialog) = step else {
                        panic!("answered with no input: {step:?}");
                    };
                    let mut held = Some(dialog);
                    let mut next = None;
                    h.step(|ui| {
                        if let Some(dialog) = held.take() {
                            next = Some(dialog.record(ui, &theme, None));
                        }
                    });
                    step = next.expect("the frame recorded");
                }
                match &step {
                    DialogStep::Answered(answer) => assert_eq!(name(answer), expected),
                    DialogStep::Up(dialog) => panic!("{key:?} answers {dialog:?}"),
                }
            }
        }
    }
}
