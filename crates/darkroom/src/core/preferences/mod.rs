pub(crate) mod error;
pub(crate) mod interface_size;
pub(crate) mod live_preferences;
pub(crate) mod preference_edit;
pub(crate) mod preferences_store;
pub(crate) mod recent_documents;

use std::io;
use std::path::{self, Path, PathBuf};

use common::{SerdeFormat, fs};
use glam::IVec2;
use lens::{MlModel, MlModelPaths};
use palantir::widget::domain;
use palantir::{ColorScheme, ImageFilter, Preference, Size};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::core::document_file::saved_paths::SavedPaths;
use crate::core::preferences::error::{
    PreferencesLoadError, PreferencesParseError, PreferencesReadError, PreferencesSaveError,
};
use crate::core::preferences::interface_size::InterfaceSize;
use crate::core::preferences::recent_documents::RecentDocuments;
use crate::core::runtime_host::memory_headroom::MemoryHeadroom;
use crate::core::runtime_host::run_mode::RunMode;

/// Preferences file name, resolved inside the platform's configuration directory. RON, so it's
/// hand-editable.
const PREFERENCES_FILE: &str = "darkroom.preferences.ron";

/// Persisted session state: the document open when the app last closed, and editor behavior.
/// `#[serde(default)]` so a partial file still loads.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) document_path: Option<PathBuf>,
    /// The documents File lists to open again.
    pub(crate) recent: RecentDocuments,
    /// Reopen `document_path` on launch; when `false` the path is still remembered.
    pub(crate) load_last_document: bool,
    /// Prompt to save unsaved changes before any transition that would discard them (window
    /// close, ⌘Q, File ▸ Quit, New, Open). The prompt's "Don't ask again" checkbox clears it; the
    /// Preferences sheet can restore it.
    pub(crate) confirm_unsaved_changes: bool,
    /// Save the paths inside a document's folder relative to it, so the folder moves or is copied
    /// whole and its files go with it. When `false`, a save writes every path absolute.
    pub(crate) relative_paths: bool,
    pub(crate) interface_size: InterfaceSize,
    /// Light or dark, or the system's. Defaults to dark, as image editors ship, since a neutral
    /// dark surround is the one an image is judged against.
    pub(crate) color_scheme: Preference<ColorScheme>,
    pub(crate) run_mode: RunMode,
    /// The memory left free for everything else, past which kept node outputs are dropped.
    pub(crate) memory_headroom: MemoryHeadroom,
    /// Main window geometry from the last session.
    pub(crate) window: Option<WindowState>,
    /// Image-viewer toolbar choices, shared by all viewer tabs.
    pub(crate) viewer: ViewerPreferences,
    /// Default ONNX model paths copied into newly authored ML node inputs.
    pub(crate) ml_models: MlModelPaths,
    pub(crate) library_folder: Option<PathBuf>,
}

/// Backdrop behind and around a viewer's image, as offered by the viewer toolbar's swatch row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ViewerBg {
    /// The editor's canvas fill.
    #[default]
    Theme,
    Black,
    White,
    /// Neutral checkerboard, the transparency reference.
    Checker,
}

/// Persisted image-viewer toolbar state: one global setting, not per tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct ViewerPreferences {
    pub(crate) bg: ViewerBg,
    /// Magnification sampling for the shown image. Defaults to `Nearest`
    /// for pixel peeping; zoomed-out minification always stays linear.
    pub(crate) mag_filter: ImageFilter,
}

impl Default for ViewerPreferences {
    fn default() -> Self {
        Self {
            bg: ViewerBg::default(),
            mag_filter: ImageFilter::Nearest,
        }
    }
}

/// Persisted main-window geometry. `size` is logical pixels, so it restores to the same apparent
/// size on a differently-scaled monitor; `desktop_pos` is in the unit the desktop places windows
/// in, absent when the platform doesn't report it (Wayland). Of a maximized window both are what it
/// returns to.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct WindowState {
    /// Logical inner size `(w, h)`, positive on both axes, as palantir opens no window of
    /// another; a file without one holds no window state.
    #[serde(
        serialize_with = "write_window_size",
        deserialize_with = "read_window_size"
    )]
    pub(crate) size: Size,
    #[serde(default)]
    pub(crate) maximized: bool,
    /// Outer position `(x, y)`, as `WindowPlacement` holds it; `None` on Wayland.
    #[serde(default)]
    pub(crate) desktop_pos: Option<IVec2>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's `serialize_with` passes the field by reference"
)]
fn write_window_size<S: Serializer>(size: &Size, serializer: S) -> Result<S::Ok, S::Error> {
    (size.w, size.h).serialize(serializer)
}

/// A window size as the file holds it, refused unless positive on both axes: the load is where
/// a bad size stops, before it reaches the window.
fn read_window_size<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Size, D::Error> {
    let (w, h) = <(f32, f32)>::deserialize(deserializer)?;
    if domain::is_positive(w) && domain::is_positive(h) {
        Ok(Size::new(w, h))
    } else {
        Err(de::Error::custom(format_args!(
            "a window size must be positive on both axes, got ({w}, {h})"
        )))
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            document_path: None,
            recent: RecentDocuments::default(),
            load_last_document: true,
            confirm_unsaved_changes: true,
            relative_paths: true,
            interface_size: InterfaceSize::DEFAULT,
            color_scheme: Preference::Fixed(ColorScheme::Dark),
            run_mode: RunMode::default(),
            memory_headroom: MemoryHeadroom::default(),
            window: None,
            viewer: ViewerPreferences::default(),
            ml_models: MlModelPaths::default(),
            library_folder: None,
        }
    }
}

impl Preferences {
    /// Whether `other` holds the same choices: everything but the window's geometry, which moves
    /// with each resize and is written only on the way out.
    ///
    /// Destructured, so a field added to [`Preferences`] does not compile until it says which it is.
    pub(crate) fn same_choices(&self, other: &Self) -> bool {
        let Self {
            document_path,
            recent,
            load_last_document,
            confirm_unsaved_changes,
            relative_paths,
            interface_size,
            color_scheme,
            run_mode,
            memory_headroom,
            window: _,
            viewer,
            ml_models,
            library_folder,
        } = self;
        *document_path == other.document_path
            && *recent == other.recent
            && *load_last_document == other.load_last_document
            && *confirm_unsaved_changes == other.confirm_unsaved_changes
            && *relative_paths == other.relative_paths
            && *interface_size == other.interface_size
            && *color_scheme == other.color_scheme
            && *run_mode == other.run_mode
            && *memory_headroom == other.memory_headroom
            && *viewer == other.viewer
            && *ml_models == other.ml_models
            && *library_folder == other.library_folder
    }

    /// How a document save writes its paths, as [`Self::relative_paths`] says.
    pub(crate) const fn saved_paths(&self) -> SavedPaths {
        if self.relative_paths {
            SavedPaths::Relative
        } else {
            SavedPaths::Absolute
        }
    }

    /// Read the preferences from `path`. A missing file is a first run and reads as the defaults;
    /// a file that cannot be read or parsed is an error, so the caller can report it and leave the
    /// file as the user has it.
    fn load_from(path: &Path) -> Result<Self, PreferencesLoadError> {
        Self::read(path).map(Option::unwrap_or_default)
    }

    /// [`Self::load_from`], `None` for a missing file. A relative path, which only a person writes
    /// there, is taken against the file's folder, as the working directory differs between a
    /// terminal and a desktop launch.
    fn read(path: &Path) -> Result<Option<Self>, PreferencesLoadError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(PreferencesReadError {
                    path: path.to_path_buf(),
                    source,
                }
                .into());
            }
        };
        let mut read: Self =
            SerdeFormat::Ron
                .deserialize(&bytes)
                .map_err(|source| PreferencesParseError {
                    path: path.to_path_buf(),
                    source: Box::new(source),
                })?;
        let folder = path.parent().unwrap_or(path);
        for held in read.single_paths().flatten() {
            *held = absolute_in(folder, held);
        }
        read.recent = read
            .recent
            .iter()
            .map(|listed| absolute_in(folder, listed))
            .collect();
        Ok(Some(read))
    }

    /// Each path but the recent documents'.
    fn single_paths(&mut self) -> impl Iterator<Item = &mut Option<PathBuf>> {
        let Self {
            document_path,
            ml_models,
            library_folder,
            ..
        } = self;
        [document_path, library_folder]
            .into_iter()
            .chain(ml_models.iter_mut())
    }

    /// What the file can hold: everything but a path that is not Unicode, which text has no form
    /// for. The session keeps such a path, so one never stops the rest from being saved. Refused: a
    /// lossy or byte form, in a file a person edits.
    fn storable(&self) -> Self {
        let is_text = |path: &Path| {
            let is_text = path.to_str().is_some();
            if !is_text {
                tracing::warn!(
                    target: "darkroom::preferences",
                    path = %path.display(),
                    "a path that is not Unicode is not saved"
                );
            }
            is_text
        };
        let mut kept = self.clone();
        kept.recent.retain(is_text);
        for path in kept.single_paths() {
            path.take_if(|path| !is_text(path));
        }
        kept
    }

    /// What two editors make of one file: each choice `session` changed since `base`, what it last
    /// knew of the file, and what `on_disk` holds of the rest, by the smallest choice a person makes.
    /// The window is the session's, as its owner is on screen.
    ///
    /// Destructured, so a field added to [`Preferences`] does not compile until it says how it merges.
    fn merged(on_disk: &Self, base: &Self, session: &Self) -> Self {
        fn choice<T: Clone + PartialEq>(on_disk: &T, base: &T, session: &T) -> T {
            let changed = session != base;
            if changed { session } else { on_disk }.clone()
        }
        let Self {
            document_path,
            recent,
            load_last_document,
            confirm_unsaved_changes,
            relative_paths,
            interface_size,
            color_scheme,
            run_mode,
            memory_headroom,
            window,
            viewer: ViewerPreferences { bg, mag_filter },
            ml_models,
            library_folder,
        } = session;
        let disk = on_disk;
        let mut models = MlModelPaths::default();
        for model in MlModel::ALL {
            let [disk, base, session] =
                [&disk.ml_models, &base.ml_models, ml_models].map(|paths| paths.get(model));
            *models.get_mut(model) = choice(&disk, &base, &session).map(Path::to_path_buf);
        }
        Self {
            document_path: choice(&disk.document_path, &base.document_path, document_path),
            recent: recent.merged(&disk.recent, &base.recent),
            load_last_document: choice(
                &disk.load_last_document,
                &base.load_last_document,
                load_last_document,
            ),
            confirm_unsaved_changes: choice(
                &disk.confirm_unsaved_changes,
                &base.confirm_unsaved_changes,
                confirm_unsaved_changes,
            ),
            relative_paths: choice(&disk.relative_paths, &base.relative_paths, relative_paths),
            interface_size: choice(&disk.interface_size, &base.interface_size, interface_size),
            color_scheme: choice(&disk.color_scheme, &base.color_scheme, color_scheme),
            run_mode: choice(&disk.run_mode, &base.run_mode, run_mode),
            memory_headroom: choice(
                &disk.memory_headroom,
                &base.memory_headroom,
                memory_headroom,
            ),
            window: *window,
            viewer: ViewerPreferences {
                bg: choice(&disk.viewer.bg, &base.viewer.bg, bg),
                mag_filter: choice(&disk.viewer.mag_filter, &base.viewer.mag_filter, mag_filter),
            },
            ml_models: models,
            library_folder: choice(&disk.library_folder, &base.library_folder, library_folder),
        }
    }

    fn save_to(&self, path: &Path) -> Result<(), PreferencesSaveError> {
        let bytes = SerdeFormat::Ron.serialize(&self.storable())?;
        fs::publish_bytes(path, &bytes, fs::PublicationMode::Durable).map_err(|source| {
            PreferencesSaveError::Write {
                path: path.to_path_buf(),
                source,
            }
        })
    }
}

/// `path` of a file in `folder`, absolute. An empty one is unset and stays so.
fn absolute_in(folder: &Path, path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return PathBuf::new();
    }
    let joined = folder.join(path);
    path::absolute(&joined).unwrap_or(joined)
}

#[cfg(test)]
mod tests;
