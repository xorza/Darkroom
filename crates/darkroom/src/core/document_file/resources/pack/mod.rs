//! Pack Resources: each file a document reads copied into its resources folder, off the frame. What
//! the document reads, and the edit that points it at the copies, are
//! [`repoint`](crate::core::edit::repoint)'s.
//!
//! - **Pack Resources copies each file the document reads into its resources folder** and points
//!   the paths there, as one edit. The folder is the one an archive unpacks into, so a plain
//!   document reads the copies beside it and a save as an archive bundles them. As Blender's Pack
//!   Resources ([packed
//!   data](https://docs.blender.org/manual/en/4.2/files/blend/packed_data.html)), less its "packing
//!   will happen on the next save": here the copy is the pack.
//! - **A file is read once**: streamed into a temporary file in the folder while it is hashed,
//!   then renamed to the name its digest gives, or dropped where a copy of it is there.
//! - **A file that cannot be packed stays where it is and is named**: one that is missing, and one
//!   past [`MAX_RESOURCE_BYTES`], which no unpack would take.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use common::{CancelToken, fs};
use thiserror::Error;

use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::resources::MAX_RESOURCE_BYTES;
use crate::core::document_file::resources::hashed_copy::CopyError;
use crate::core::document_file::resources::resource_name::ResourceName;
use crate::core::document_file::resources::staged::Staging;

/// Why a pack stopped.
#[derive(Debug, Error)]
pub(crate) enum PackError {
    #[error("the pack was cancelled")]
    Cancelled,
    #[error("could not read {path}", path = .path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("could not write into {path}", path = .path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// What a pack did with the files it was to copy.
#[derive(Debug, Default)]
pub(crate) struct Packed {
    /// The path of each file it copied, and of its copy.
    pub(crate) copies: BTreeMap<String, String>,
    left_out: Vec<LeftOut>,
}

/// A file a pack left where it is, or is not.
#[derive(Debug, PartialEq, Eq, Error)]
enum LeftOut {
    #[error("{0} is missing")]
    Missing(String),
    #[error("{0} is not a file")]
    NotAFile(String),
    /// No unpack would take it.
    #[error("{0} is over {max} GiB", max = MAX_RESOURCE_BYTES >> 30)]
    TooLarge(String),
}

impl Packed {
    /// What the status line says of the files left out; `None` with none.
    pub(crate) fn left_out_line(&self) -> Option<String> {
        let first = self.left_out.first()?;
        Some(match self.left_out.len() {
            1 => format!("1 file was not packed: {first}"),
            count => format!("{count} files were not packed, the first: {first}"),
        })
    }
}

/// Those of `read`, the files a document reads, that are to be copied into `root`, its resources
/// folder: each that is no copy there. One in another document's resources folder is among them, as
/// that document's folder is a person's to delete.
pub(crate) fn sources(mut read: BTreeSet<String>, root: &Path) -> BTreeSet<String> {
    read.retain(|path| {
        let path = Path::new(path);
        ResourceName::of_unpacked(path).is_none_or(|name| name.unpacked_in(root) != path)
    });
    read
}

/// Copy each of `sources` into `root` under `<digest>/<file name>`, or say why not.
pub(crate) fn copy_all(
    sources: &BTreeSet<String>,
    root: &Path,
    progress: &JobProgress,
) -> Result<Packed, PackError> {
    progress.begin(sources.len());
    let staging = Staging::new(root);
    let mut packed = Packed::default();
    for source in sources {
        let path = Path::new(source);
        let left_out = match fs::metadata(path) {
            Err(_) => Some(LeftOut::Missing(source.clone())),
            Ok(metadata) if !metadata.is_file() => Some(LeftOut::NotAFile(source.clone())),
            Ok(metadata) if metadata.len() > MAX_RESOURCE_BYTES => {
                Some(LeftOut::TooLarge(source.clone()))
            }
            Ok(_) => match copy_in(path, &staging, &progress.cancel)? {
                Some(copy) => {
                    packed.copies.insert(source.clone(), copy);
                    None
                }
                None => Some(LeftOut::TooLarge(source.clone())),
            },
        };
        packed.left_out.extend(left_out);
        progress.advance();
    }
    Ok(packed)
}

/// Copy the file at `source` into `staging` under `<digest>/<file name>`; the copy's path, or
/// `None` for one that grew past [`MAX_RESOURCE_BYTES`] since it was measured, left where it is.
fn copy_in(
    source: &Path,
    staging: &Staging<'_>,
    cancel: &CancelToken,
) -> Result<Option<String>, PackError> {
    let read = |error| PackError::Read {
        path: source.to_path_buf(),
        source: error,
    };
    let write = |error| PackError::Write {
        path: staging.root.to_path_buf(),
        source: error,
    };
    let mut input = fs::open(source).map_err(read)?.take(MAX_RESOURCE_BYTES + 1);
    let staged = staging
        .read(&mut input, cancel)
        .map_err(|error| match error {
            CopyError::Read(_) if cancel.is_cancelled() => PackError::Cancelled,
            CopyError::Read(source) => read(source),
            CopyError::Write(source) => write(source),
        })?;
    if staged.copy.len > MAX_RESOURCE_BYTES {
        return Ok(None);
    }
    let name = ResourceName::new(&staged.copy.digest, source);
    let target = staged.commit(&name).map_err(write)?;
    target
        .into_os_string()
        .into_string()
        .map(Some)
        .map_err(|_| {
            write(io::Error::new(
                io::ErrorKind::InvalidData,
                "the path is not UTF-8",
            ))
        })
}

#[cfg(test)]
mod tests;
