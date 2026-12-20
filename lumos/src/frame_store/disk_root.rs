//! [`DiskRoot`]: a directory the frame store writes into, held to disk.

use std::path::{Path, PathBuf};

use common::{FileSystem, fs};

use crate::frame_store::error::FrameStoreError;

/// A directory the frame store writes into, created if missing, on a file system that keeps its
/// files on disk.
///
/// A frame spills because the run's frames do not fit in memory. On tmpfs or ramfs (`/tmp` on
/// current Linux distributions) a spilled byte is memory again, filling the file system and
/// evicting the pages the plan counted on, so such a root is refused.
#[derive(Debug)]
pub(crate) struct DiskRoot {
    path: PathBuf,
}

impl DiskRoot {
    /// `path`, created with its parents, refused on a memory-backed file system.
    pub(crate) fn create(path: &Path) -> Result<Self, FrameStoreError> {
        fs::create_dir_all(path).map_err(|source| FrameStoreError::CreateDir {
            path: path.to_path_buf(),
            source,
        })?;
        let resolved = fs::canonicalize(path).map_err(|source| FrameStoreError::CreateDir {
            path: path.to_path_buf(),
            source,
        })?;
        if let Some(filesystem) = FileSystem::memory_backed(&resolved) {
            return Err(FrameStoreError::MemoryBackedDir {
                path: path.to_path_buf(),
                filesystem,
            });
        }
        Ok(Self { path: resolved })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the disk holding the directory has `needed` bytes free, so a run is refused before
    /// it writes rather than when the disk fills hours in. Passes when the disk could not be read.
    ///
    /// # Errors
    ///
    /// [`FrameStoreError::InsufficientSpace`].
    pub(super) fn ensure_space(&self, needed: u64) -> Result<(), FrameStoreError> {
        space_for(&self.path, needed, FileSystem::free_space(&self.path))
    }
}

/// `needed` bytes against the `available` the disk holding `path` has free.
fn space_for(path: &Path, needed: u64, available: Option<u64>) -> Result<(), FrameStoreError> {
    match available {
        Some(available) if available < needed => Err(FrameStoreError::InsufficientSpace {
            path: path.to_path_buf(),
            needed,
            available,
        }),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::frame_store::disk_root::space_for;
    use crate::frame_store::error::FrameStoreError;

    #[test]
    fn a_spill_the_disk_cannot_hold_is_refused() {
        let path = Path::new("/scratch");
        let error = space_for(path, 2_100_000, Some(2_099_999)).unwrap_err();
        assert!(
            matches!(
                &error,
                FrameStoreError::InsufficientSpace { path: at, needed: 2_100_000, available: 2_099_999 }
                    if at == path
            ),
            "{error:?}"
        );
        assert!(space_for(path, 2_100_000, Some(2_100_000)).is_ok());
        assert!(space_for(path, 2_100_000, None).is_ok());
    }
}
