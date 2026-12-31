//! [`PreferenceEdit`]: one choice of the preferences, as a widget hands it over.

use std::path::PathBuf;

use palantir::{ColorScheme, ImageFilter, Preference};

use crate::core::io::preferences::interface_size::InterfaceSize;
use crate::core::io::preferences::memory_headroom::MemoryHeadroom;
use crate::core::io::preferences::ml_model_kind::MlModelKind;
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::io::preferences::{Preferences, ViewerBg};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PreferenceEdit {
    ColorScheme(Preference<ColorScheme>),
    InterfaceSize(InterfaceSize),
    LoadLastDocument(bool),
    ConfirmUnsavedChanges(bool),
    RelativePaths(bool),
    /// None for no folder.
    LibraryFolder(Option<PathBuf>),
    MemoryHeadroom(MemoryHeadroom),
    RunMode(RunMode),
    /// The model file of one kind of ML node; none for no model.
    MlModel {
        kind: MlModelKind,
        path: Option<PathBuf>,
    },
    ViewerBg(ViewerBg),
    ViewerFilter(ImageFilter),
}

impl Preferences {
    pub(crate) fn set(&mut self, edit: PreferenceEdit) {
        match edit {
            PreferenceEdit::ColorScheme(scheme) => self.color_scheme = scheme,
            PreferenceEdit::InterfaceSize(size) => self.interface_size = size,
            PreferenceEdit::LoadLastDocument(load) => self.load_last_document = load,
            PreferenceEdit::ConfirmUnsavedChanges(ask) => self.confirm_unsaved_changes = ask,
            PreferenceEdit::RelativePaths(relative) => self.relative_paths = relative,
            PreferenceEdit::LibraryFolder(folder) => self.library_folder = folder,
            PreferenceEdit::MemoryHeadroom(headroom) => self.memory_headroom = headroom,
            PreferenceEdit::RunMode(mode) => self.run_mode = mode,
            PreferenceEdit::MlModel { kind, path } => *kind.path_mut(&mut self.ml_models) = path,
            PreferenceEdit::ViewerBg(bg) => self.viewer.bg = bg,
            PreferenceEdit::ViewerFilter(filter) => self.viewer.mag_filter = filter,
        }
    }
}
