//! [`DialogStart`]: where a file dialog opens.

use std::path::{Path, PathBuf};

/// Where a dialog opens, and the name a save starts from. Default is where the system last left it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DialogStart {
    pub(super) folder: Option<PathBuf>,
    pub(super) file_name: Option<String>,
}

impl DialogStart {
    /// In `folder`.
    pub(crate) fn within(folder: Option<&Path>) -> Self {
        Self {
            folder: folder.map(Path::to_path_buf),
            file_name: None,
        }
    }

    /// In the folder of `file`.
    pub(crate) fn beside(file: Option<&Path>) -> Self {
        Self::within(file.and_then(Path::parent))
    }

    /// In the folder of `file`, on its name.
    pub(crate) fn at(file: &Path) -> Self {
        let start = Self::beside(Some(file));
        // A dialog takes text alone.
        match file.file_name().and_then(|name| name.to_str()) {
            Some(name) => start.named(name),
            None => start,
        }
    }

    pub(crate) fn named(self, file_name: impl Into<String>) -> Self {
        Self {
            file_name: Some(file_name.into()),
            ..self
        }
    }
}
