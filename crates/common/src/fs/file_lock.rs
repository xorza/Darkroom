//! [`FileLock`]: one holder of a file at a time, across processes.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

/// An exclusive hold on a file, made when it is not there. It ends as this drops, or as the
/// process ends in any way, so a lock found free means its holder is gone.
#[derive(Debug)]
pub struct FileLock {
    #[expect(dead_code, reason = "held open, which holds the lock")]
    file: File,
}

impl FileLock {
    /// Wait until no one else holds `path`.
    pub fn lock(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = open(path.as_ref())?;
        file.lock()?;
        Ok(Self { file })
    }

    /// `None` while another holder has `path`.
    pub fn try_lock(path: impl AsRef<Path>) -> io::Result<Option<Self>> {
        let file = open(path.as_ref())?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(test)]
mod tests {
    use crate::fs::file_lock::FileLock;
    use crate::fs::temp_dir::TempDir;

    #[test]
    fn a_file_has_one_holder_until_it_drops() {
        let dir = TempDir::new("common-file-lock");
        let path = dir.join("a.lock");
        let held = FileLock::try_lock(&path).unwrap().expect("no one held it");
        assert!(FileLock::try_lock(&path).unwrap().is_none());
        assert!(FileLock::try_lock(dir.join("b.lock")).unwrap().is_some());
        drop(held);
        let held = FileLock::lock(&path).unwrap();
        assert!(FileLock::try_lock(&path).unwrap().is_none());
        drop(held);
        assert!(FileLock::try_lock(&path).unwrap().is_some());
    }
}
