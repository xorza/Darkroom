//! The preferences page: a form over [`Preferences`], one row a setting.
//!
//! A widget gives the [`PreferenceEdit`] it stands for, and `App` persists what changed. The
//! "Browse…" buttons raise [`AppCommand::PickMlModel`], whose dialog blocks.

use std::borrow::Cow;
use std::path::{self, Path, PathBuf};

use common::fs;
use lens::MlModelPaths;
use palantir::Recording;
use palantir::{
    Align, Axis, Button, Checkbox, ColorScheme, ComboBox, Configure, DragValue, Grid, GridScope,
    Panel, Preference, RadioGroup, RadioLook, Rect, SizeSpec, Spacing, Text, TextEdit, TextWrap,
    Track, UiCommands, VAlign, WidgetId,
};

use crate::core::io::preferences::Preferences;
use crate::core::io::preferences::interface_size::InterfaceSize;
use crate::core::io::preferences::memory_headroom::MemoryHeadroom;
use crate::core::io::preferences::ml_model_kind::MlModelKind;
use crate::core::io::preferences::preference_edit::PreferenceEdit;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::link::Link;
use crate::gui::widgets::support;

/// The preferences form for one record pass.
#[derive(Debug)]
pub(crate) struct PreferencesForm<'a> {
    pub(crate) theme: &'a Theme,
}

impl PreferencesForm<'_> {
    pub(crate) fn show(self, ui: &mut Ui, preferences: &Preferences) {
        let theme = self.theme;
        // One grid for every group, so the label, control and button columns line up.
        Grid::new()
            .id_salt("preferences_form")
            .size(SizeSpec::FILL_W)
            .cols(&[Track::HUG, Track::FILL, Track::HUG])
            .rows(&form_rows(theme))
            .gap(theme.space.md)
            .line_gap(theme.space.xs)
            .show(ui, |grid| {
                self.scheme_row(grid, preferences.color_scheme);
                self.interface_size_row(grid, preferences.interface_size);
                let toggles: [(_, _, _, fn(bool) -> _); 3] = [
                    (
                        "On start",
                        preferences.load_last_document,
                        "Open the last document",
                        PreferenceEdit::LoadLastDocument,
                    ),
                    (
                        "On close",
                        preferences.confirm_unsaved_changes,
                        "Ask to save changes",
                        PreferenceEdit::ConfirmUnsavedChanges,
                    ),
                    (
                        "Paths",
                        preferences.relative_paths,
                        "Write those inside the project folder as relative",
                        PreferenceEdit::RelativePaths,
                    ),
                ];
                for (row, (when, on, label, edit)) in (BEHAVIOR_ROW..).zip(toggles) {
                    self.label(grid, when, row);
                    grid.cell((row, 1), |ui| {
                        Checkbox::new(on)
                            .label(label)
                            .align(VAlign::Center)
                            .show(ui)
                            .on_change(ui, move |on| prefer(edit(on)))
                    });
                }
                // Caller-supplied ONNX files, as lumos ships none.
                self.model_row(
                    grid,
                    ModelRow {
                        row: MODELS_ROW,
                        label: "Denoise model",
                        kind: MlModelKind::Denoise,
                        download_label: "Download DeepSNR",
                        download_url: "https://starnetastro.com/cli-tools/deepsnr/",
                    },
                    &preferences.ml_models,
                );
                self.model_row(
                    grid,
                    ModelRow {
                        row: MODELS_ROW + 2,
                        label: "Star removal model",
                        kind: MlModelKind::StarRemoval,
                        download_label: "Download StarNet",
                        download_url: "https://starnetastro.com/cli-tools/starnet/",
                    },
                    &preferences.ml_models,
                );
                self.library_row(grid, preferences.library_folder.as_deref());
                self.headroom_row(grid, preferences.memory_headroom);
            });
    }

    /// The memory left free for everything else: kept automatically, or a size in GiB. The field shows only
    /// while that is off, as a figure the automatic headroom does not use would read as its
    /// size; turning it off starts it at [`SET_HEADROOM_GIB`].
    fn headroom_row(&self, grid: &mut GridScope<'_, Ui>, headroom: MemoryHeadroom) {
        let row = RESOURCES_ROW + 1;
        let theme = self.theme;
        self.label(grid, "Free memory", row);
        grid.cell((row, 1), |ui| {
            Panel::hstack()
                .id_salt("headroom")
                .gap(theme.space.md)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    Checkbox::new(headroom == MemoryHeadroom::Auto)
                        .label("Kept automatically")
                        .show(ui)
                        .on_change(ui, |auto| {
                            prefer(PreferenceEdit::MemoryHeadroom(if auto {
                                MemoryHeadroom::Auto
                            } else {
                                MemoryHeadroom::Gib(SET_HEADROOM_GIB)
                            }))
                        });
                    let MemoryHeadroom::Gib(set) = headroom else {
                        return;
                    };
                    // Once a gesture, not each step of a scrub: the change is a write of the file.
                    DragValue::new(i64::from(set))
                        .id(WidgetId::from_hash("darkroom.preferences.headroom"))
                        .range(1.0..=f64::from(MAX_HEADROOM_GIB))
                        .speed(0.1)
                        .suffix(" GiB")
                        .show(ui)
                        .on_commit(ui, |gib| {
                            let gib =
                                u32::try_from(gib).expect("the field's range holds it in a u32");
                            prefer(PreferenceEdit::MemoryHeadroom(MemoryHeadroom::Gib(gib)))
                        });
                })
        });
    }

    /// The library folder: a path field, empty for none, and a Browse button that raises
    /// [`AppCommand::PickLibraryFolder`].
    fn library_row(&self, grid: &mut GridScope<'_, Ui>, folder: Option<&Path>) {
        let row = RESOURCES_ROW;
        self.label(grid, "Library folder", row);
        let shown = folder.map_or_else(Default::default, Path::to_string_lossy);
        grid.cell((row, 1), |ui| {
            TextEdit::new(shown)
                .id(library_folder_wid())
                .align(VAlign::Center)
                .size(SizeSpec::FILL_W)
                .min_size((PATH_FIELD_MIN, 0.0))
                .placeholder("No folder")
                .show(ui)
                .on_commit(ui, |text| {
                    prefer(PreferenceEdit::LibraryFolder(committed_path(&text)))
                })
        });
        grid.cell((row, 2), |ui| {
            Button::new()
                .id_salt("browse_library")
                .label("Browse…")
                .align(VAlign::Center)
                .show(ui)
                .on_click(ui, |_| UiAction::App(AppCommand::PickLibraryFolder))
        });
    }

    /// The scheme: a segmented track of System, Light and Dark, each with its icon, all in view, as
    /// macOS's Appearance setting shows them.
    fn scheme_row(&self, grid: &mut GridScope<'_, Ui>, scheme: Preference<ColorScheme>) {
        let row = APPEARANCE_ROW;
        self.label(grid, "Theme", row);
        grid.cell((row, 1), |ui| {
            RadioGroup::new(&scheme)
                .id(scheme_wid())
                .axis(Axis::X)
                .look(RadioLook::Segment(None))
                .align(Align::LEFT)
                .show(ui, |ui, options| {
                    for pick in SCHEMES {
                        options
                            .option(pick)
                            .label(scheme_label(pick))
                            .show_with(ui, |ui, text| {
                                let side = text.line_height();
                                scheme_icon(pick).draw(
                                    ui,
                                    Rect::new(0.0, 0.0, side, side),
                                    text.color,
                                );
                            });
                    }
                })
                .on_change(ui, |scheme| prefer(PreferenceEdit::ColorScheme(scheme)))
        });
    }

    /// The interface size dropdown.
    fn interface_size_row(&self, grid: &mut GridScope<'_, Ui>, size: InterfaceSize) {
        let row = APPEARANCE_ROW + 1;
        self.label(grid, "Interface size", row);
        grid.cell((row, 1), |ui| {
            ComboBox::new(&size, InterfaceSize::OFFERED, |size| size.label())
                .id(interface_size_wid())
                .align(Align::LEFT)
                .show(ui)
                .on_change(ui, |size| prefer(PreferenceEdit::InterfaceSize(size)))
        });
    }

    /// One model-path row: a label, a path field (Enter or click-away commits, Escape drops, a
    /// blank commit unsets the model), a Browse button, and under the field an error line when the
    /// committed path is broken, then a download hint.
    ///
    /// Shows the path `kind` names in `paths` and raises [`AppCommand::PickMlModel`] on Browse.
    fn model_row(&self, grid: &mut GridScope<'_, Ui>, row: ModelRow, paths: &MlModelPaths) {
        let ModelRow {
            row: at,
            label: name,
            kind,
            ..
        } = row;
        let theme = self.theme;
        let path = kind.path(paths);
        let wid = path_field_wid(kind);
        // The problem is re-statted only when the stored path changes and as an edit ends: the file may
        // have appeared or vanished, and Enter is the natural retry.
        let problem = grid.ui().with_state::<PathField, _>(wid, |_, field| {
            if field.checked.as_deref() != path {
                field.check(path);
            }
            field.problem
        });
        self.label(grid, name, at);
        // Borrowed for a UTF-8 path, every path that round-trips through this field.
        let shown = path.map_or(Cow::Borrowed(""), Path::to_string_lossy);
        let mut edit = TextEdit::new(shown)
            .id(wid)
            .align(VAlign::Center)
            .size(SizeSpec::FILL_W)
            .min_size((PATH_FIELD_MIN, 0.0))
            .placeholder("No model");
        if problem.is_some() {
            edit = edit.style(&theme.field_error);
        }
        grid.cell((at, 1), |ui| {
            edit.show(ui)
                .on_commit(ui, move |text| {
                    let path = committed_path(&text);
                    prefer(PreferenceEdit::MlModel { kind, path })
                })
                .on_end(ui, move |_| UiAction::App(AppCommand::RecheckMlModel(kind)))
        });

        grid.cell((at, 2), |ui| {
            Button::new()
                .id_salt(("browse", name))
                .label("Browse…")
                .align(VAlign::Center)
                .show(ui)
                .on_click(ui, move |_| UiAction::App(AppCommand::PickMlModel(kind)))
        });

        grid.cell((at + 1, 1), |ui| {
            Panel::vstack()
                .id_salt(("notes", name))
                .size(SizeSpec::FILL_W)
                .margin(Spacing::new(0.0, 0.0, 0.0, theme.space.sm))
                .gap(theme.space.xs)
                .show(ui, |ui| {
                    if let Some(problem) = problem {
                        Text::new(problem)
                            .id_salt("problem")
                            .style(&support::colored_text(
                                ui,
                                theme.status.error,
                                theme.font.caption,
                            ))
                            .text_wrap(TextWrap::Wrap)
                            .size(SizeSpec::FILL_W)
                            .show(ui);
                    }
                    download_hint(ui, theme, row);
                })
        });
    }

    fn label(&self, grid: &mut GridScope<'_, Ui>, text: &'static str, row: u16) {
        let theme = self.theme;
        grid.cell((row, 0), |ui| {
            Text::new(text)
                .id_salt(("label", text))
                .style(&support::muted_text(ui, theme, theme.font.body))
                .align(VAlign::Center)
                .show(ui)
        });
    }
}

const fn prefer(edit: PreferenceEdit) -> UiAction {
    UiAction::App(AppCommand::Prefer(edit))
}

/// The form's grid rows, each group's first, past an empty row that sets it off from the group
/// above; a model takes two, its field's and its notes'.
const APPEARANCE_ROW: u16 = 0;
/// Past the theme and the size.
const BEHAVIOR_ROW: u16 = APPEARANCE_ROW + 2 + 1;
/// Past the three toggles.
const MODELS_ROW: u16 = BEHAVIOR_ROW + 3 + 1;
/// Past the two models: the library's folder and the memory's headroom.
const RESOURCES_ROW: u16 = MODELS_ROW + 2 * 2 + 1;
const ROW_COUNT: usize = RESOURCES_ROW as usize + 2;

/// The size a set headroom starts at when the automatic one is turned off: Auto's floor, ComfyUI's
/// smallest default, a starting point to edit from.
const SET_HEADROOM_GIB: u32 = 2;

/// The most a set headroom takes: a workstation's memory, past which no machine keeps more free.
const MAX_HEADROOM_GIB: u32 = 256;

/// Every row of the form: a row of controls is a row's height, so a checkbox row and a field row
/// pitch alike, a model's notes hug their text, and proximity, not a divider or a caption, groups
/// the rest.
fn form_rows(theme: &Theme) -> [Track; ROW_COUNT] {
    let mut rows = [Track::fixed(theme.row_height()); ROW_COUNT];
    for first in [BEHAVIOR_ROW, MODELS_ROW, RESOURCES_ROW] {
        rows[usize::from(first) - 1] = Track::fixed(theme.space.sm);
    }
    for notes in [MODELS_ROW + 1, MODELS_ROW + 3] {
        rows[usize::from(notes)] = Track::HUG;
    }
    rows
}

/// One ML-model row's fixed description: its name, which preference a Browse pick writes, and
/// where the file comes from.
#[derive(Clone, Copy, Debug)]
struct ModelRow {
    /// The form's grid row the field sits in; its notes take the next.
    row: u16,
    label: &'static str,
    kind: MlModelKind,
    download_label: &'static str,
    download_url: &'static str,
}

/// Floor of a path field, which fills the leftover column width.
const PATH_FIELD_MIN: f32 = 280.0;

/// The path a commit of `text` sets: none for a blank text, as scenarium reads a blank path as
/// unset, else the path typed, never trimmed, as a file name may start or end in a space. A
/// relative one is taken against the working directory as it is committed, as a later launch has
/// another.
fn committed_path(text: &str) -> Option<PathBuf> {
    (!text.trim().is_empty()).then(|| path::absolute(text).unwrap_or_else(|_| PathBuf::from(text)))
}

/// What's wrong with a set model path, or `None` when it's healthy. Stats the filesystem, so never
/// call it per frame.
fn path_problem(p: &Path) -> Option<&'static str> {
    if fs::is_dir(p) {
        return Some("Points at a folder \u{2014} pick the .onnx file inside");
    }
    if !fs::is_file(p) {
        return Some("File not found");
    }
    let onnx = p
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("onnx"));
    (!onnx).then_some("Not an .onnx file")
}

/// Cross-frame state for a [`PreferencesForm::model_row`] path field: the path's health, as the
/// last change of the stored path or the last commit found it.
#[derive(Default, Debug)]
struct PathField {
    /// The path [`Self::problem`] was found for, `None` for an unset model.
    checked: Option<PathBuf>,
    /// Nothing for an unset model: the ML nodes are optional.
    problem: Option<&'static str>,
}

impl PathField {
    fn check(&mut self, path: Option<&Path>) {
        self.problem = path.and_then(path_problem);
        self.checked = path.map(Path::to_path_buf);
    }
}

/// Have the row of `kind` look at its file again: a pick may give the same path back, its file there
/// by now.
pub(crate) fn recheck(commands: &mut UiCommands, kind: MlModelKind) {
    commands.change_state::<PathField>(path_field_wid(kind), |field| *field = PathField::default());
}

fn path_field_wid(kind: MlModelKind) -> WidgetId {
    WidgetId::from_hash(("darkroom.preferences.ml_model_path", kind))
}

/// The CLI tools ship as a zip of self-contained binaries plus the model weights; only the `.onnx`
/// matters, so the guidance is the same for every model.
const DOWNLOAD_HINT: &str = ", unzip it, and choose the .onnx file inside.";

/// The schemes the Theme row offers, the system's first, as macOS lists Auto beside Light and
/// Dark and Zed's `theme.mode` takes `system`, `light` or `dark`.
const SCHEMES: [Preference<ColorScheme>; 3] = [
    Preference::System,
    Preference::Fixed(ColorScheme::Light),
    Preference::Fixed(ColorScheme::Dark),
];

/// A scheme's icon on the Theme row: a monitor for the system's, a sun and a moon, as most theme
/// switchers mark the three.
const fn scheme_icon(scheme: Preference<ColorScheme>) -> Icon {
    match scheme {
        Preference::System => Icon::Monitor,
        Preference::Fixed(ColorScheme::Light) => Icon::Sun,
        Preference::Fixed(ColorScheme::Dark) => Icon::Moon,
    }
}

const fn scheme_label(scheme: Preference<ColorScheme>) -> &'static str {
    match scheme {
        Preference::System => "System",
        Preference::Fixed(ColorScheme::Light) => "Light",
        Preference::Fixed(ColorScheme::Dark) => "Dark",
    }
}

pub(crate) fn library_folder_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.preferences.library_folder")
}

fn scheme_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.preferences.scheme")
}

fn interface_size_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.preferences.interface_size")
}

/// Guidance line under a model row: a link to the download URL, then muted unzip instructions.
fn download_hint(ui: &mut Ui, theme: &Theme, row: ModelRow) {
    let ModelRow {
        download_label: link_label,
        download_url: url,
        ..
    } = row;
    let wid = WidgetId::from_hash(("darkroom.preferences.download_hint", link_label));
    Panel::hstack()
        .id_salt("hint")
        .size(SizeSpec::FILL_W)
        .child_align(VAlign::Top)
        .show(ui, |ui| {
            // The destination shows under the pointer, as the text does not spell it out.
            Link::new(wid, link_label)
                .tooltip(url)
                .size(theme.font.caption)
                .show(ui, theme)
                .on_click(ui, move |_| UiAction::App(AppCommand::OpenUrl(url)));
            Text::new(DOWNLOAD_HINT)
                .style(&support::muted_text(ui, theme, theme.font.caption))
                .text_wrap(TextWrap::Wrap)
                .size(SizeSpec::FILL_W)
                .show(ui);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    use glam::{UVec2, Vec2};
    use palantir::{Key, Modifiers, PointerButton};

    use crate::gui::frame::sheet::Sheet;
    use crate::gui::main_window::sheet;
    use crate::gui::ui_action::test_internals::{self, Harness};
    use common::{TempDir, TempFile, internals};
    use palantir::{App, Commands, Frame, WheelDelta, Window, WindowSettings};

    /// A blank text unsets a path; any other is the path typed, absolute, its spaces kept.
    #[test]
    fn a_blank_text_commits_no_path() {
        for (text, path) in [("", None), ("  ", None), (" a", Some(" a"))] {
            assert_eq!(
                committed_path(text),
                path.map(|path| path::absolute(path).unwrap()),
                "{text:?}"
            );
        }
    }

    /// Each offered scheme wears its own icon and label.
    #[test]
    fn each_scheme_wears_its_own_icon() {
        assert_eq!(
            SCHEMES.map(|pick| (scheme_icon(pick), scheme_label(pick))),
            [
                (Icon::Monitor, "System"),
                (Icon::Sun, "Light"),
                (Icon::Moon, "Dark"),
            ]
        );
    }

    #[test]
    fn path_problem_classifies_missing_dir_and_extension() {
        // A directory is distinguished from a truly absent path — pointing
        // at the unzipped folder is the mistake the download hint warns of.
        let dir = TempDir::new("darkroom-path-dir");
        assert_eq!(
            path_problem(dir.path()),
            Some("Points at a folder \u{2014} pick the .onnx file inside")
        );
        let missing = TempFile::with_extension("darkroom-path-missing", "onnx");
        assert_eq!(path_problem(missing.path()), Some("File not found"));
        // Real files: a wrong extension flags; `.onnx` passes in any case.
        let wrong = TempFile::with_extension("darkroom-path-wrong", "txt");
        fs::write(wrong.path(), b"x").unwrap();
        assert_eq!(path_problem(wrong.path()), Some("Not an .onnx file"));
        let onnx = TempFile::with_extension("darkroom-path-upper", "ONNX");
        fs::write(onnx.path(), b"x").unwrap();
        assert_eq!(path_problem(onnx.path()), None);
        // A name that is not Unicode is checked as itself, not as its lossy text, which names
        // another file. APFS refuses such a name, so there is nothing to check on it.
        let mut odd = dir.join(internals::non_unicode_name(1));
        odd.set_extension("onnx");
        if fs::write(&odd, b"x").is_ok() {
            assert_eq!(path_problem(&odd), None);
            assert_eq!(
                path_problem(Path::new(&*odd.to_string_lossy())),
                Some("File not found"),
                "the lossy text names no file"
            );
        }
    }

    /// A model's row alone, as its section shows it, whose pick gives the same path again.
    #[derive(Debug)]
    struct ModelRowApp<'a> {
        row: ModelRow,
        preferences: &'a mut Preferences,
        picks: Vec<MlModelKind>,
    }

    impl App for ModelRowApp<'_> {
        type Action = UiAction;

        fn update(
            &mut self,
            _: &Window,
            actions: vec::Drain<'_, UiAction>,
            commands: &mut Commands<UiAction>,
        ) {
            for action in actions {
                match action {
                    UiAction::App(AppCommand::PickMlModel(kind)) => {
                        self.picks.push(kind);
                        recheck(commands, kind);
                    }
                    UiAction::App(AppCommand::Prefer(edit)) => self.preferences.set(edit),
                    UiAction::App(AppCommand::RecheckMlModel(kind)) => recheck(commands, kind),
                    other => panic!("no model's row raises {other:?}"),
                }
            }
        }

        fn record(&self, frame: Frame<'_, UiAction>) {
            let ui = frame.begin(WindowSettings::default());
            let theme = &Theme::new(ColorScheme::Dark);
            Grid::new()
                .auto_id()
                .size(SizeSpec::FILL_W)
                .cols(&[Track::HUG, Track::FILL, Track::HUG])
                .rows(&[Track::HUG; 2])
                .show(ui, |grid| {
                    PreferencesForm { theme }.model_row(
                        grid,
                        self.row,
                        &self.preferences.ml_models,
                    );
                });
        }
    }

    /// One frame of the row, and what its button picked in it.
    fn model_frame(
        h: &mut Harness,
        row: ModelRow,
        preferences: &mut Preferences,
    ) -> Vec<MlModelKind> {
        let mut app = ModelRowApp {
            row,
            preferences,
            picks: Vec::new(),
        };
        h.frame_app(&mut app);
        app.picks
    }

    const DENOISE: ModelRow = ModelRow {
        row: 0,
        label: "Denoise model",
        kind: MlModelKind::Denoise,
        download_label: "download",
        download_url: "https://example.invalid",
    };

    fn problem(h: &Harness) -> Option<&'static str> {
        h.window()
            .state::<PathField>(path_field_wid(DENOISE.kind))?
            .problem
    }

    /// A model whose file came back reads healthy once Browse picks the same path again, which
    /// changes no preference.
    #[test]
    fn browse_checks_the_same_path_again() {
        let file = TempFile::with_extension("darkroom-path-back", "onnx");
        let mut preferences = Preferences::default();
        preferences.ml_models.denoise = Some(file.path().to_path_buf());
        let mut h = test_internals::mono_harness(UVec2::new(800, 200));
        model_frame(&mut h, DENOISE, &mut preferences);
        model_frame(&mut h, DENOISE, &mut preferences);
        assert_eq!(problem(&h), Some("File not found"));
        fs::write(file.path(), b"x").unwrap();
        model_frame(&mut h, DENOISE, &mut preferences);
        assert_eq!(problem(&h), Some("File not found"), "no stat a frame");

        h.click(h.widgets(Some("Browse"))[0].id);
        let picked = model_frame(&mut h, DENOISE, &mut preferences);
        assert_eq!(picked, [MlModelKind::Denoise]);
        assert_eq!(problem(&h), None);
    }

    /// A drag on the memory field sets the preference once, as it ends: 20 px at 0.1 GiB a pixel
    /// from 2 is 4. The sheet scrolls in a window shorter than it, so its last field is reached.
    #[test]
    fn the_memory_field_is_reached_and_sets_once() {
        let theme = Theme::new(ColorScheme::Dark);
        let mut preferences = Preferences {
            memory_headroom: MemoryHeadroom::Gib(2),
            ..Preferences::default()
        };
        let mut h = test_internals::mono_harness(UVec2::new(800, 300));
        let mut frame = |h: &mut Harness| {
            h.frame(|ui| sheet::show(ui, &theme, Sheet::Preferences, &preferences));
            for action in h.take_actions() {
                let UiAction::App(AppCommand::Prefer(edit)) = action else {
                    panic!("the field sets a preference: {action:?}");
                };
                preferences.set(edit);
            }
            preferences.memory_headroom
        };
        let field = WidgetId::from_hash("darkroom.preferences.headroom");
        frame(&mut h);
        frame(&mut h);
        let window = Rect::new(0.0, 0.0, 800.0, 300.0);
        let at = h.rect(field).expect("the form shows the field").center();
        assert!(!window.contains(at), "past the window's end");
        h.scroll(
            Vec2::new(400.0, 150.0),
            WheelDelta::pixels(Vec2::new(0.0, 2000.0)),
        );
        frame(&mut h);
        frame(&mut h);
        let at = h.rect(field).expect("the form shows the field").center();
        assert!(window.contains(at), "scrolled into view");

        h.press(at, PointerButton::Left);
        h.drag_to(at + Vec2::new(10.0, 0.0));
        assert_eq!(frame(&mut h), MemoryHeadroom::Gib(2), "held at 3");
        h.drag_to(at + Vec2::new(20.0, 0.0));
        assert_eq!(frame(&mut h), MemoryHeadroom::Gib(2), "held at 4");
        h.release(PointerButton::Left);
        assert_eq!(frame(&mut h), MemoryHeadroom::Gib(4));
    }

    /// Each control over a choice hands over its own, which the form then shows; the automatic one
    /// turned off starts the memory at [`SET_HEADROOM_GIB`].
    #[test]
    fn a_pick_hands_over_the_choice_it_shows() {
        let theme = Theme::new(ColorScheme::Dark);
        let mut preferences = Preferences {
            color_scheme: Preference::System,
            memory_headroom: MemoryHeadroom::Auto,
            ..Preferences::default()
        };
        let mut h = test_internals::mono_harness(UVec2::new(800, 1200));
        let frame = |h: &mut Harness, preferences: &mut Preferences| {
            h.frame(|ui| PreferencesForm { theme: &theme }.show(ui, preferences));
        };
        frame(&mut h, &mut preferences);
        let set_gib = MemoryHeadroom::Gib(SET_HEADROOM_GIB);
        let dark = Preference::Fixed(ColorScheme::Dark);
        for (label, edit) in [
            ("Dark", PreferenceEdit::ColorScheme(dark)),
            (
                "Open the last document",
                PreferenceEdit::LoadLastDocument(false),
            ),
            (
                "Ask to save changes",
                PreferenceEdit::ConfirmUnsavedChanges(false),
            ),
            (
                "Write those inside the project folder as relative",
                PreferenceEdit::RelativePaths(false),
            ),
            (
                "Kept automatically",
                PreferenceEdit::MemoryHeadroom(set_gib),
            ),
            (
                "Kept automatically",
                PreferenceEdit::MemoryHeadroom(MemoryHeadroom::Auto),
            ),
        ] {
            h.click(h.widgets(Some(label))[0].id);
            frame(&mut h, &mut preferences);
            let actions = h.take_actions();
            let [UiAction::App(AppCommand::Prefer(handed))] = &*actions else {
                panic!("{label}: one choice: {actions:?}");
            };
            assert_eq!(*handed, edit, "{label}");
            preferences.set(edit);
            frame(&mut h, &mut preferences);
        }
    }

    /// Escape drops the draft: the path and field go back to the committed value and nothing is
    /// queued. Enter writes the typed path and queues one change, and the missing file it names
    /// shows its problem; a blank commit unsets the model, which has none.
    #[test]
    fn escape_restores_the_path_and_enter_commits_it() {
        let wid = path_field_wid(DENOISE.kind);
        let committed = Some(path::absolute("/a.onnx").unwrap());
        let mut preferences = Preferences::default();
        preferences.ml_models.denoise.clone_from(&committed);
        let mut h = test_internals::mono_harness(UVec2::new(800, 200));
        let frame = |h: &mut Harness, preferences: &mut Preferences| {
            model_frame(h, DENOISE, preferences);
        };
        let type_x = |h: &mut Harness, preferences: &mut Preferences| {
            let center = h.rect(wid).expect("path field arranged").center();
            h.click(center);
            frame(h, preferences);
            h.key(Key::End);
            frame(h, preferences);
            h.key(Key::Char('x'));
            frame(h, preferences);
            let typed = &preferences.ml_models.denoise;
            assert_eq!(*typed, committed, "typing writes nothing");
        };

        frame(&mut h, &mut preferences);
        type_x(&mut h, &mut preferences);
        h.key(Key::Escape);
        for _ in 0..3 {
            frame(&mut h, &mut preferences);
        }
        assert_eq!(
            preferences.ml_models.denoise, committed,
            "Escape must not write the draft"
        );

        type_x(&mut h, &mut preferences);
        h.key(Key::Enter);
        frame(&mut h, &mut preferences);
        assert_eq!(
            preferences.ml_models.denoise,
            Some(path::absolute("/a.onnxx").unwrap()),
            "Enter writes the draft"
        );
        assert_eq!(
            preferences.ml_models.star_removal, None,
            "the row writes only the path its kind names"
        );
        assert_eq!(problem(&h), Some("File not found"));

        // Spaces alone are blank: the commit unsets the model.
        h.hold_modifiers(Modifiers::CTRL);
        h.key(Key::Char('a'));
        h.hold_modifiers(Modifiers::NONE);
        frame(&mut h, &mut preferences);
        h.type_text("  ");
        h.key(Key::Enter);
        frame(&mut h, &mut preferences);
        assert_eq!(
            preferences.ml_models.denoise, None,
            "a blank commit unsets the model"
        );
        assert_eq!(problem(&h), None, "an unset model has no problem");
    }
}
