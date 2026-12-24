//! The conflict prompt: the document's file is not the version this session read or wrote last.

use std::path::{Path, PathBuf};

use palantir::{Ui, WidgetId};

use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton};
use crate::gui::theme::Theme;

/// A save that found another version of the file at `path`, and wrote nothing.
#[derive(Debug)]
pub(super) struct ConflictPrompt {
    path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConflictChoice {
    Cancel,
    Overwrite,
    /// The default, which keeps both versions.
    SaveAs,
}

impl ConflictPrompt {
    pub(super) const fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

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
            wid: button_wid(part),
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

fn button_wid(part: &'static str) -> WidgetId {
    WidgetId::from_hash(("darkroom.conflict", part))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use glam::UVec2;
    use palantir::{ColorScheme, Harness, Key};

    use crate::gui::app::conflict_dialog::{ConflictChoice, ConflictPrompt};
    use crate::gui::theme::Theme;

    /// Return keeps both versions, and Esc writes nothing.
    #[test]
    fn return_saves_as_another_file_and_escape_cancels() {
        let theme = Theme::new(ColorScheme::Dark);
        let prompt = ConflictPrompt::new(PathBuf::from("/p/a.darkroom"));
        for (key, choice) in [
            (Key::Enter, ConflictChoice::SaveAs),
            (Key::Escape, ConflictChoice::Cancel),
        ] {
            let mut h = Harness::new(UVec2::new(1200, 800));
            for _ in 0..2 {
                assert_eq!(h.frame_value(|ui| prompt.record(ui, &theme)), None);
            }
            h.key(key);
            assert_eq!(h.frame_value(|ui| prompt.record(ui, &theme)), Some(choice));
        }
    }
}
