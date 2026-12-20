//! Why a filesystem path could not be identified: genuine I/O failure or a run cancelled
//! mid-walk, attributed to the one node whose input declared the path rather than aborting the
//! run.

use std::io;
use std::path::{Path, PathBuf};

/// Why a path has no identity.
///
/// Nothing here is an [`FsPathId`](crate::exec::cache::stamp_job::FsPathId) variant, absence
/// included. An error dressed as a value let "I could not see this" fold into a digest as a
/// stable identity, so the node kept reusing a cached result while what it could not see
/// changed. A path that is not there is the same answer: the node gets no digest and runs
/// uncached, with a warning naming the path.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StampError {
    /// The path would not read: not there, a directory that would not list, an entry that would
    /// not stat, or a file with no modification time. `path` is the one that failed, which inside
    /// a directory is the entry.
    #[error("{}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// The run was cancelled mid-walk.
    #[error("the run was cancelled")]
    Cancelled,
}

impl StampError {
    /// The [`Io`](Self::Io) error of `path`, for a `map_err`.
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self + '_ {
        move |source| Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}
