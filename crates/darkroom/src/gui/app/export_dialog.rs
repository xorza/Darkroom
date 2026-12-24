//! The export dialog: each path the exported definitions hold, each bundled or stripped, and
//! the export it asks for.

use std::collections::BTreeSet;

use palantir::{Checkbox, Configure, Panel, SizeSpec, Text, TextWrap, Ui, VAlign, WidgetId, fmt};
use scenarium::{CompoundId, Library};

use crate::core::document::Document;
use crate::core::io::export::{ExportPath, export_paths};
use crate::gui::app::confirm_dialog::{ConfirmDialog, DialogButton, scroll_list};
use crate::gui::format::bytes::Bytes;
use crate::gui::theme::Theme;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExportChoice {
    Cancel,
    Export,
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
            .filter(|(path, picked)| **picked && !path.output)
            .map(|(path, _)| path.path.clone())
            .collect()
    }

    /// Record the dialog over this frame; the answer given in it.
    pub(super) fn record(&mut self, ui: &mut Ui, theme: &Theme) -> Option<ExportChoice> {
        let title = ui.fmt(format_args!("Export \u{201c}{}\u{201d}", self.name));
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
            dismissed: ExportChoice::Cancel,
            buttons: &[
                DialogButton {
                    part: "cancel",
                    label: "Cancel",
                    answer: ExportChoice::Cancel,
                },
                DialogButton {
                    part: "export",
                    label: "Export\u{2026}",
                    answer: ExportChoice::Export,
                },
            ],
        }
        .show(
            ui,
            theme,
            |ui| {
                scroll_list(ui, NAME, |ui| {
                    for (idx, (path, picked)) in
                        self.paths.iter().zip(&mut self.bundled).enumerate()
                    {
                        path_row(ui, theme, idx, path, picked);
                    }
                });
            },
            |_| {},
        )
    }
}

/// One path's row: the tick that bundles it, off for an output, the path, and its size.
fn path_row(ui: &mut Ui, theme: &Theme, idx: usize, path: &ExportPath, picked: &mut bool) {
    Panel::hstack()
        .id(WidgetId::from_hash(("darkroom.export.path", idx)))
        .size(SizeSpec::FILL_W)
        .gap(theme.space.sm)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            if path.output {
                Text::new("output, stripped")
                    .style(&support::muted_text(ui, theme, theme.font.caption))
                    .show(ui);
            } else {
                Checkbox::new(picked)
                    .id(bundle_wid(idx))
                    .label("bundle")
                    .show(ui);
            }
            Text::new(path.path.as_str())
                .style(&support::body_text(ui, theme))
                .text_wrap(TextWrap::EllipsisMiddle)
                .size(SizeSpec::FILL_W)
                .show(ui);
            let size = match path.size {
                Some(bytes) => fmt!(ui, "{}", Bytes::new(bytes)),
                None => ui.intern("missing"),
            };
            Text::new(size)
                .style(&support::muted_text(ui, theme, theme.font.caption))
                .show(ui);
        });
}

fn bundle_wid(idx: usize) -> WidgetId {
    WidgetId::from_hash(("darkroom.export.bundle", idx))
}

#[cfg(test)]
mod tests {
    use glam::UVec2;
    use palantir::ColorScheme;
    use palantir::Harness;

    use crate::core::io::export::ExportPath;
    use crate::gui::app::confirm_dialog::part_wid;
    use crate::gui::app::export_dialog::{ExportChoice, ExportDialog, NAME, bundle_wid};
    use crate::gui::theme::Theme;
    use scenarium::CompoundId;

    /// Each input path starts stripped; a tick bundles it, an output offers no tick, and Export
    /// reports the paths ticked.
    #[test]
    fn a_ticked_path_is_bundled_and_the_rest_stripped() {
        let path = |path: &str, output| ExportPath {
            path: path.to_string(),
            size: Some(4),
            output,
        };
        let mut dialog = ExportDialog {
            compound: CompoundId::from_u128(1),
            name: "Calibrate".to_string(),
            paths: vec![
                path("/a.fits", false),
                path("/b.fits", false),
                path("/out", true),
            ],
            bundled: vec![false; 3],
        };
        let theme = Theme::new(ColorScheme::Dark);
        let mut h = Harness::new(UVec2::new(900, 700));
        h.prime(2, |ui| {
            dialog.record(ui, &theme);
        });
        assert!(dialog.bundled().is_empty(), "stripped by default");
        assert!(h.rect(bundle_wid(2)).is_none(), "an output offers no tick");
        h.click(bundle_wid(1));
        h.frame(|ui| {
            dialog.record(ui, &theme);
        });
        h.click(part_wid(NAME, "export"));
        let choice = h.frame_value(|ui| dialog.record(ui, &theme));
        assert_eq!(choice, Some(ExportChoice::Export));
        assert_eq!(
            dialog.bundled().into_iter().collect::<Vec<_>>(),
            ["/b.fits"]
        );
    }
}
