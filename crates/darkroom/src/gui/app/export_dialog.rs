//! The export dialog: each path the exported definitions hold, each bundled or stripped, and
//! the export it asks for.

use std::collections::BTreeSet;

use palantir::{Checkbox, Configure, Panel, SizeSpec, Text, TextWrap, VAlign, WidgetId, fmt};
use scenarium::{CompoundId, Library};

use crate::core::document::Document;
use crate::core::io::export::{ExportPath, ExportPathKind, export_paths};
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton, scroll_list};
use crate::gui::format::bytes::Bytes;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::dialog_choice::{DialogChoice, DialogTick, ExportChoice};
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

const NAME: &str = "export";

/// An export waiting on its dialog: the compound, the paths it holds, and which the person picked
/// to bundle, none at first.
#[derive(Debug)]
pub(super) struct ExportDialog {
    compound: CompoundId,
    name: String,
    paths: Vec<ExportPath>,
    bundled: Vec<bool>,
}

impl ExportDialog {
    /// The dialog for exporting `document`'s compound `compound`, reading the size of each path
    /// it holds once, here.
    pub(super) fn new(document: &Document, compound: CompoundId, library: &Library) -> Self {
        let paths = export_paths(document, compound, library);
        Self {
            compound,
            name: document
                .graphs
                .compound(compound)
                .expect("an exported compound is held")
                .decl
                .name
                .clone(),
            bundled: vec![false; paths.len()],
            paths,
        }
    }

    pub(super) const fn compound(&self) -> CompoundId {
        self.compound
    }

    pub(super) fn bundled(&self) -> BTreeSet<String> {
        self.paths
            .iter()
            .zip(&self.bundled)
            .filter(|(_, picked)| **picked)
            .map(|(path, _)| path.path.clone())
            .collect()
    }

    /// Whether the export carries the file of path `idx`.
    pub(super) fn bundle(&mut self, idx: usize, on: bool) {
        self.bundled[idx] = on;
    }

    /// Record the dialog over this frame.
    pub(super) fn record(&self, ui: &mut Ui, theme: &Theme) {
        let title = ui.intern_fmt(format_args!("Export \u{201c}{}\u{201d}", self.name));
        let note = if self.paths.is_empty() {
            "It holds no path."
        } else {
            "A path left unticked is stripped, and the receiver's default takes its place; a \
             ticked one travels in the file."
        };
        ConfirmDialog {
            name: NAME,
            title,
            note,
            dismissed: DialogChoice::Export(ExportChoice::Cancel),
            buttons: &[
                DialogButton {
                    part: "cancel",
                    label: "Cancel",
                    answer: DialogChoice::Export(ExportChoice::Cancel),
                },
                DialogButton {
                    part: "export",
                    label: "Export\u{2026}",
                    answer: DialogChoice::Export(ExportChoice::Export),
                },
            ],
        }
        .show(
            ui,
            theme,
            |ui| {
                scroll_list(ui, NAME, |ui| {
                    for (idx, (path, &picked)) in self.paths.iter().zip(&self.bundled).enumerate() {
                        path_row(ui, theme, idx, path, picked);
                    }
                });
            },
            |_| {},
        );
    }
}

/// One path's row: the tick that bundles it, or why an export strips it, the path, and its size.
fn path_row(ui: &mut Ui, theme: &Theme, idx: usize, path: &ExportPath, picked: bool) {
    Panel::hstack()
        .id(WidgetId::from_hash(("darkroom.export.path", idx)))
        .size(SizeSpec::FILL_W)
        .gap(theme.space.sm)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            let muted = support::muted_text(ui, theme, theme.font.caption);
            match path.kind {
                ExportPathKind::Input { .. } => {
                    Checkbox::new(picked)
                        .id(bundle_wid(idx))
                        .label("bundle")
                        .show(ui)
                        .on_change(ui, move |on| {
                            UiAction::App(AppCommand::Tick(DialogTick::Bundle { idx, on }))
                        });
                }
                ExportPathKind::Folder => {
                    Text::new("folder, stripped").style(&muted).show(ui);
                }
                ExportPathKind::Output => {
                    Text::new("output, stripped").style(&muted).show(ui);
                }
            }
            Text::new(path.path.as_str())
                .style(&support::body_text(ui, theme))
                .text_wrap(TextWrap::EllipsisMiddle)
                .size(SizeSpec::FILL_W)
                .show(ui);
            if let ExportPathKind::Input { size } = path.kind {
                let size = match size {
                    Some(bytes) => fmt!(ui, "{}", Bytes::new(bytes)),
                    None => ui.intern("missing"),
                };
                Text::new(size).style(&muted).show(ui);
            }
        });
}

pub(super) fn bundle_wid(idx: usize) -> WidgetId {
    WidgetId::from_hash(("darkroom.export.bundle", idx))
}

#[cfg(test)]
mod tests {
    use crate::gui::frame::dialog_choice::DialogTick;
    use crate::gui::ui_action::UiAction;
    use crate::gui::ui_action::test_internals;
    use glam::UVec2;
    use palantir::ColorScheme;

    use crate::core::io::export::{ExportPath, ExportPathKind};
    use crate::gui::app::confirm_dialog::part_wid;
    use crate::gui::app::export_dialog::{ExportDialog, NAME, bundle_wid};
    use crate::gui::frame::app_command::AppCommand;
    use crate::gui::frame::dialog_choice::{DialogChoice, ExportChoice};
    use crate::gui::theme::Theme;
    use scenarium::CompoundId;

    /// Each input path starts stripped; a tick bundles it, an output and a folder offer none, and
    /// Export reports the paths ticked.
    #[test]
    fn a_ticked_path_is_bundled_and_the_rest_stripped() {
        let path = |path: &str, kind| ExportPath {
            path: path.to_string(),
            kind,
        };
        let input = ExportPathKind::Input { size: Some(4) };
        let mut dialog = ExportDialog {
            compound: CompoundId::from_u128(1),
            name: "Calibrate".to_string(),
            paths: vec![
                path("/a.fits", input),
                path("/b.fits", input),
                path("/out", ExportPathKind::Output),
                path("/folder", ExportPathKind::Folder),
            ],
            bundled: vec![false; 4],
        };
        let theme = Theme::new(ColorScheme::Dark);
        let mut h = test_internals::harness(UVec2::new(900, 700));
        h.prime(2, |ui| {
            dialog.record(ui, &theme);
        });
        assert!(dialog.bundled().is_empty(), "stripped by default");
        for stripped in [2, 3] {
            assert!(
                h.rect(bundle_wid(stripped)).is_none(),
                "{stripped}: no tick"
            );
        }
        h.click(bundle_wid(1));
        h.frame(|ui| {
            dialog.record(ui, &theme);
        });
        let ticks = h.take_actions();
        let [UiAction::App(AppCommand::Tick(DialogTick::Bundle { idx: 1, on: true }))] = ticks[..]
        else {
            panic!("one tick: {ticks:?}");
        };
        dialog.bundle(1, true);
        h.click(part_wid(NAME, "export"));
        h.frame(|ui| dialog.record(ui, &theme));
        let actions = h.take_actions();
        let export = DialogChoice::Export(ExportChoice::Export);
        assert!(
            matches!(actions[..], [UiAction::App(AppCommand::Answer(answer))] if answer == export),
            "{actions:?}"
        );
        assert_eq!(
            dialog.bundled().into_iter().collect::<Vec<_>>(),
            ["/b.fits"]
        );
    }
}
