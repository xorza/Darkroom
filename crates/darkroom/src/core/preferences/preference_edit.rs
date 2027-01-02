//! [`PreferenceEdit`]: one choice of the preferences, as a widget hands it over.

use std::path::PathBuf;

use palantir::{ColorScheme, ImageFilter, Preference};

use crate::core::preferences::interface_size::InterfaceSize;
use crate::core::preferences::{Preferences, ViewerBg};
use crate::core::runtime_host::memory_headroom::MemoryHeadroom;
use crate::core::runtime_host::run_mode::RunMode;
use lens::MlModel;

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
    /// The file of one ML node's model; none for no model.
    MlModel {
        model: MlModel,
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
            PreferenceEdit::MlModel { model, path } => *self.ml_models.get_mut(model) = path,
            PreferenceEdit::ViewerBg(bg) => self.viewer.bg = bg,
            PreferenceEdit::ViewerFilter(filter) => self.viewer.mag_filter = filter,
        }
    }
}
