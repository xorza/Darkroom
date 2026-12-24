//! The files a `.darkroomz` carries beside its document, under `resources/`, and their unpack
//! beside the archive.
//!
//! - **An entry is named by the digest of its content**, `resources/<digest>/<file name>`, so two
//!   files of one name do not clash, one file bundled twice is one entry, and a changed file is a
//!   new entry. Refused: the file name alone with a size and modified-time check, which is a guess
//!   about what a name holds.
//! - **Resources unpack beside the archive**, into `<archive file name>-resources/`, as the disk
//!   cache sits in `-cache/`, so a path in memory is an absolute path as any other. Refused:
//!   reading the archive in place, which every path reader would have to know; a temp folder per
//!   session, which unpacks at every open. Cost: the bytes are on disk twice.
//! - **An unpacked file is whole, checked and read-only**: written under a temporary name, held to
//!   the digest its entry's name gives and renamed into place. As Go keeps its module cache
//!   read-only.
//! - **An open and a scan never delete an unpacked file**, as another document may name it. The
//!   cost is stale bytes in the folder, which Go's module cache accepts too, cleared by an explicit
//!   command alone ([`go clean -modcache`](https://go.dev/ref/mod#go-clean-modcache)); a person may
//!   delete the folder, as each open unpacks again.
//! - **A save of an archive bundles each unpacked file its document names**, of any archive's
//!   resources folder, under the digest its folder gives, so a Save As keeps them; an export adds
//!   the files the person picked, hashed as they are read. Files stream from disk, so none holds
//!   every file in memory. One that is nowhere does not fail the save, or an archive that lacks an
//!   entry could never be saved again: its name is kept and the person is told.
//! - **Only a regular file under `resources/` is unpacked**, to the place its [`ResourceName`]
//!   gives, which leads nowhere else: a link, or an entry longer or shorter than its header says is
//!   refused and named in the load report, as an archive is another person's data
//!   ([CVE-2025-29787](https://www.sentinelone.com/vulnerability-database/cve-2025-29787/)). Its
//!   path in memory still names the place it would unpack to, which a save finds in the archive.
//!   A path not of the digest form names no entry: it is a file in a folder that happens to be
//!   called `resources`.
//! - **An unpack is held to the free space, not to a total**: what is not unpacked yet either fits
//!   by the sizes its headers give, or none of it is written, so an archive of a few megabytes
//!   cannot fill the disk of whoever opens it or lists its folder. Refused: a cap, as a real project
//!   may hold hundreds of GiB.
//! - **An unpack stops between two files and inside one**, on its job's cancel. What it unpacked
//!   stays, as the next open takes it.
//! - **An entry unpacks when a path that names it enters memory**: every one at the open of the
//!   archive, and those a compound names when the library copies it in, by the unpacked file's
//!   place in the library folder. Cost: sending that document on means exporting it with the
//!   resource again.

pub(crate) mod bundle;
mod hashed_copy;
pub(crate) mod pack;
pub(crate) mod resource_name;
mod staged;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use common::{CancelToken, FileSystem, fs};
use thiserror::Error;
use zip::ZipArchive;
use zip::result::ZipError;

use crate::core::document::Document;
use crate::core::io::document::error::DocumentLoadError;
use crate::core::io::document::file_job::JobProgress;
use crate::core::io::document::resources::hashed_copy::CopyError;
use crate::core::io::document::resources::resource_name::ResourceName;
use crate::core::io::document::resources::staged::Staged;

/// The folder of an archive's entries, and the prefix a bundled path reads in its document.
pub(crate) const RESOURCES: &str = "resources";

/// The most bytes one resource entry may hold: past it the entry is refused, so a crafted archive
/// cannot fill a disk.
pub(crate) const MAX_RESOURCE_BYTES: u64 = 4 << 30;

/// The folder an archive's resources unpack into, `<archive file name>-resources` beside it.
pub(crate) fn folder(archive: &Path) -> PathBuf {
    let mut name = archive
        .file_name()
        .map_or_else(Default::default, ToOwned::to_owned);
    name.push("-resources");
    archive.with_file_name(name)
}

/// Why an entry a document names was not unpacked, named in the load report.
#[derive(Debug, Error)]
pub(crate) enum RefusedEntry {
    #[error("the archive holds no entry {name}")]
    Missing { name: String },
    #[error("{name} is not a regular file")]
    NotAFile { name: String },
    #[error("{name} holds {size} bytes, over the {max} byte limit", max = MAX_RESOURCE_BYTES)]
    TooLarge { name: String, size: u64 },
    #[error(
        "the {count} resources to unpack take {size} bytes, and {path} has {free} bytes free",
        path = .path.display()
    )]
    NoSpace {
        path: PathBuf,
        /// The entries none of which was written.
        count: usize,
        size: u64,
        free: u64,
    },
    #[error("{name} is not as long as its header says")]
    WrongLength { name: String },
    #[error("{name} does not hold the content its name's digest names")]
    DigestMismatch { name: String },
    #[error("could not read {name}")]
    Read {
        name: String,
        #[source]
        source: ZipError,
    },
    #[error("could not unpack into {path}", path = .path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

impl RefusedEntry {
    /// The entries it says were not unpacked.
    pub(crate) const fn count(&self) -> usize {
        match self {
            Self::NoSpace { count, .. } => *count,
            _ => 1,
        }
    }
}

/// Whether [`unpack`] has a file to write: `document` names an entry of `zip`, the archive at
/// `archive`, that is not in the resources folder.
pub(crate) fn needs_unpack(zip: &ZipArchive<File>, archive: &Path, document: &Document) -> bool {
    let root = folder(archive);
    root.to_str().is_some()
        && still_packed(document, &root)
            .iter()
            .any(|name| zip.index_for_name(name.as_str()).is_some())
}

/// Each entry `document` names that is not unpacked in `root`.
fn still_packed(document: &Document, root: &Path) -> BTreeSet<ResourceName> {
    let mut named = BTreeSet::new();
    document.for_each_path(|_, value| named.extend(ResourceName::parse(value)));
    named.retain(|name| !fs::is_file(name.unpacked_in(root)));
    named
}

/// Unpack each entry of `zip`, the archive at `archive`, that `document` names into the archive's
/// resources folder, and put the absolute path of its place there in place of each name, unpacked
/// or refused. An entry already unpacked is not written again. What it refused, each once, or
/// [`DocumentLoadError::Cancelled`] by `progress`.
pub(crate) fn unpack(
    zip: &mut ZipArchive<File>,
    archive: &Path,
    document: &mut Document,
    progress: &JobProgress,
) -> Result<Vec<RefusedEntry>, DocumentLoadError> {
    let beside = archive.parent().unwrap_or(archive);
    let free = FileSystem::free_space(beside);
    unpack_within(free, zip, archive, document, progress)
}

/// [`unpack`] into a file system with `free` bytes left, `None` where it states no figure.
fn unpack_within(
    free: Option<u64>,
    zip: &mut ZipArchive<File>,
    archive: &Path,
    document: &mut Document,
    progress: &JobProgress,
) -> Result<Vec<RefusedEntry>, DocumentLoadError> {
    let root = folder(archive);
    // A path in memory is text, so the names stay relative, and `saved_paths::resolve` refuses the
    // load for them.
    if root.to_str().is_none() {
        return Ok(Vec::new());
    }
    let named = still_packed(document, &root);
    document.map_paths(|value| Some(place(&ResourceName::parse(value)?, &root)));
    let size = named
        .iter()
        .filter_map(|name| Some(zip.by_name(name.as_str()).ok()?.size()))
        .filter(|&size| size <= MAX_RESOURCE_BYTES)
        .sum();
    if let Some(free) = free
        && size > free
    {
        return Ok(vec![RefusedEntry::NoSpace {
            path: root,
            count: named.len(),
            size,
            free,
        }]);
    }
    progress.begin(named.len());
    let mut refused = Vec::new();
    for name in &named {
        let unpacked = unpack_entry(zip, &root, name, &progress.cancel);
        if progress.cancel.is_cancelled() {
            return Err(DocumentLoadError::Cancelled);
        }
        refused.extend(unpacked.err());
        progress.advance();
    }
    Ok(refused)
}

/// Put each unpacked path of `document`, in any archive's resources folder, where a load of
/// `archive` unpacks it. The bytes do not move.
pub(crate) fn relocate(document: &mut Document, archive: &Path) {
    let root = folder(archive);
    // As in `unpack`: such a folder holds nothing a document in memory can name.
    if root.to_str().is_none() {
        return;
    }
    document.map_paths(|value| Some(place(&ResourceName::of_unpacked(Path::new(value))?, &root)));
}

/// The path of `name` unpacked in `root`, a Unicode one.
fn place(name: &ResourceName, root: &Path) -> String {
    name.unpacked_in(root)
        .into_os_string()
        .into_string()
        .expect("a Unicode folder joined with a Unicode name")
}

/// Unpack the entry `name` of `zip` into `root`. A set `cancel` reads as an entry that failed.
fn unpack_entry(
    zip: &mut ZipArchive<File>,
    root: &Path,
    name: &ResourceName,
    cancel: &CancelToken,
) -> Result<(), RefusedEntry> {
    let named = || name.to_string();
    let mut entry = zip.by_name(name.as_str()).map_err(|source| match source {
        ZipError::FileNotFound => RefusedEntry::Missing { name: named() },
        source => RefusedEntry::Read {
            name: named(),
            source,
        },
    })?;
    if !entry.is_file() || entry.is_symlink() {
        return Err(RefusedEntry::NotAFile { name: named() });
    }
    let size = entry.size();
    if size > MAX_RESOURCE_BYTES {
        return Err(RefusedEntry::TooLarge {
            name: named(),
            size,
        });
    }
    let write = |source| RefusedEntry::Write {
        path: name.unpacked_in(root),
        source,
    };
    // One byte past the header's size, so an entry longer than it says is told apart.
    let staged =
        Staged::read(&mut (&mut entry).take(size + 1), root, cancel).map_err(
            |error| match error {
                CopyError::Read(source) => RefusedEntry::Read {
                    name: named(),
                    source: ZipError::Io(source),
                },
                CopyError::Write(source) => write(source),
            },
        )?;
    if staged.copy.len != size {
        return Err(RefusedEntry::WrongLength { name: named() });
    }
    if staged.copy.digest.to_hex().as_str() != name.digest() {
        return Err(RefusedEntry::DigestMismatch { name: named() });
    }
    staged.commit(root, name).map_err(write)?;
    Ok(())
}

#[cfg(test)]
mod tests;
