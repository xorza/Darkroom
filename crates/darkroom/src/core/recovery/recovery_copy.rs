//! [`RecoveryCopy`]: the files of one session in the recovery folder, held by its lock.

use std::io;
use std::path::{Path, PathBuf};

use common::{ErrorChain, FileLock, fs};

use crate::core::document::read_document::ReadDocument;
use crate::core::io::document;
use crate::core::io::document::error::DocumentLoadError;
use crate::core::recovery::recovery_file::RecoveryFile;

/// `<id>.ron` and `<id>.lock`: whoever holds the lock alone reads, writes and removes the two.
#[derive(Debug)]
pub(crate) struct RecoveryCopy {
    pub(super) file: PathBuf,
    lock_file: PathBuf,
    #[expect(dead_code, reason = "held for as long as the copy is")]
    lock: FileLock,
}

impl RecoveryCopy {
    /// The copy of the session `id`; `None` while that session, or a launch that offers its copy,
    /// holds it.
    pub(super) fn claim(folder: &Path, id: &str) -> io::Result<Option<Self>> {
        let lock_file = folder.join(format!("{id}.lock"));
        Ok(FileLock::try_lock(&lock_file)?.map(|lock| Self {
            file: file(folder, id),
            lock_file,
            lock,
        }))
    }

    pub(super) fn load(&self) -> Result<RecoveryFile<ReadDocument>, DocumentLoadError> {
        let file = fs::open(&self.file).map_err(|source| DocumentLoadError::Open {
            path: self.file.clone(),
            source,
        })?;
        document::decode_text(&document::read_text(file, &self.file)?, &self.file)
    }

    /// Remove the copy and keep the claim.
    pub(super) fn clear(&self) {
        remove(&self.file);
    }

    /// Remove the copy and its lock's file, once nothing more is written under the claim.
    pub(super) fn remove(&self) {
        self.clear();
        remove(&self.lock_file);
    }
}

/// Where the copy of the session `id` lies in `folder`.
pub(super) fn file(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.ron"))
}

/// Remove `path` if it is there; one that stays is offered again, so it is said.
pub(super) fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(
            target: "darkroom::recovery",
            path = %path.display(),
            error = %ErrorChain::new(&error),
            "a recovery file was not removed"
        );
    }
}
