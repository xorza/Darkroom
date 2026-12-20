use std::path::{Path, PathBuf};

use crate::internals;
use std::fs;

/// Reserves no file or directory. On drop, removes whatever the test created at this path,
/// including a directory used to provoke a write failure.
#[derive(Debug)]
pub struct TempFile(PathBuf);

impl TempFile {
    /// A path nothing occupies. `tag` names the fixture asking.
    pub fn new(tag: &str) -> Self {
        Self(internals::unique_temp_path(tag))
    }

    /// [`new`](Self::new) with a suffix, for code that reads the extension.
    pub fn with_extension(tag: &str, extension: &str) -> Self {
        Self(internals::unique_temp_path(tag).with_extension(extension))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn exists(&self) -> bool {
        self.0.exists()
    }

    /// The path as a string, for the fixtures that bind one as a literal.
    pub fn to_str(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if fs::remove_file(&self.0).is_err() {
            fs::remove_dir_all(&self.0).ok();
        }
    }
}
