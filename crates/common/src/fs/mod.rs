//! The file system: the one route to it outside `common`, as `clippy.toml` holds. The disk-touching
//! calls of `std::fs` and `std::path::Path` under their own names, atomic same-directory
//! publication, and the identity a cache keyed on a file compares.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the one route to the file system"
)]

pub(crate) mod file_identity;
pub(crate) mod file_lock;
pub(crate) mod folder_watch;
pub(crate) mod temp_dir;

use std::ffi::OsString;
use std::fs::{self, DirEntry, File, Metadata, OpenOptions, Permissions, ReadDir};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::{ErrorChain, platform};

/// The longest file name every system takes: 255 bytes on Linux and macOS, 255 UTF-16 units on
/// Windows, which 255 UTF-8 bytes never pass.
const NAME_BYTES_MAX: usize = 255;

/// The links a path is followed through, as many as Linux follows
/// ([path_resolution(7)](https://man7.org/linux/man-pages/man7/path_resolution.7.html)).
const LINKS_MAX: usize = 40;

/// Longer than any one write takes, so a temporary this old is one a killed process left, never a
/// write in progress.
const STALE_TEMPORARY: Duration = Duration::from_hours(24);

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    fs::read(path)
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    fs::read_to_string(path)
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    fs::write(path, bytes)
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    fs::copy(from, to)
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    fs::rename(from, to)
}

/// The folder `from` renamed to `to`, which takes the place of no file and of no folder that holds
/// something. [`rename`] does so on Unix alone: on Windows it puts the folder in a file's place.
/// Whether an empty folder at `to` gives way is the system's.
pub fn rename_dir(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    platform::rename_dir(from.as_ref(), to.as_ref())
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    fs::remove_file(path)
}

pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    fs::create_dir(path)
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    fs::create_dir_all(path)
}

pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    fs::remove_dir(path)
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    fs::remove_dir_all(path)
}

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    fs::read_dir(path)
}

/// Of a listed entry, as `DirEntry::metadata`: a link itself, not its target. On Unix one
/// `fstatat` beside the listing; on Windows the listing's own, with no call.
pub fn entry_metadata(entry: &DirEntry) -> io::Result<Metadata> {
    entry.metadata()
}

/// Following a link, as `std::fs::metadata`.
pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    fs::metadata(path)
}

/// Of a link itself, as `std::fs::symlink_metadata`.
pub fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    fs::symlink_metadata(path)
}

pub fn set_permissions(path: impl AsRef<Path>, permissions: Permissions) -> io::Result<()> {
    fs::set_permissions(path, permissions)
}

pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}

/// `path` with its links resolved, by which two paths of one file compare equal. One that does not
/// resolve, as of a file that is gone, stands as it is.
pub fn resolved(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `false` when the metadata cannot be read, as `Path::exists`.
pub fn exists(path: impl AsRef<Path>) -> bool {
    path.as_ref().exists()
}

/// `false` when the metadata cannot be read, as `Path::is_file`.
pub fn is_file(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_file()
}

/// `false` when the metadata cannot be read, as `Path::is_dir`.
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_dir()
}

/// A link at `link` to the file `original`. Windows makes one only in Developer Mode or for an
/// elevated process, and fails otherwise.
pub fn symlink(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    platform::symlink(original.as_ref(), link.as_ref())
}

/// A link at `link` to the folder `original`, as `mklink /D` makes one on Windows. Windows makes
/// it only in Developer Mode or for an elevated process, and fails otherwise.
pub fn symlink_dir(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    platform::symlink_dir(original.as_ref(), link.as_ref())
}

/// For reading, as `File::open`.
pub fn open(path: impl AsRef<Path>) -> io::Result<File> {
    File::open(path)
}

/// For writing, created or truncated, as `File::create`.
pub fn create(path: impl AsRef<Path>) -> io::Result<File> {
    File::create(path)
}

/// For reading and writing, created exclusively: an existing name fails with
/// [`io::ErrorKind::AlreadyExists`], as `File::create_new`.
pub fn create_new(path: impl AsRef<Path>) -> io::Result<File> {
    File::create_new(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationMode {
    Durable,
    Cache,
}

#[derive(Debug)]
struct Publication {
    destination: PathBuf,
    temporary: PathBuf,
    mode: PublicationMode,
}

impl Publication {
    /// Takes the file, so it is closed on every path, before a failure drops `self` and removes the
    /// temporary: Windows refuses to remove an open file.
    fn seal(&self, mut file: File) -> io::Result<()> {
        file.flush()?;
        prepare_destination(&file, &self.destination, self.mode)?;
        if self.mode == PublicationMode::Durable {
            platform::sync(&file)?;
        }
        Ok(())
    }
}

impl Drop for Publication {
    fn drop(&mut self) {
        if !self.temporary.as_os_str().is_empty() {
            fs::remove_file(&self.temporary).ok();
        }
    }
}

/// A file that atomically replaces its destination only when [`commit`](Self::commit) succeeds.
/// Dropping it removes the temporary and keeps the destination, so readers see a complete file.
/// A destination that is a link stays one, and the file it names is replaced, as Qt's `QSaveFile`
/// resolves the chain ([source](https://github.com/qt/qtbase/blob/dev/src/corelib/io/qsavefile.cpp)).
/// Refused: replacing the link, which parts the two files with no word; `canonicalize`, which
/// fails on a link to a file not made yet.
#[derive(Debug)]
pub struct AtomicFile {
    // The handle must close before `Publication` removes the path on Windows.
    file: File,
    publication: Publication,
}

impl AtomicFile {
    /// A new temporary beside `destination`, for reading and writing; a name another writer holds
    /// is skipped.
    pub fn new(destination: impl AsRef<Path>, mode: PublicationMode) -> io::Result<Self> {
        let destination = link_target(destination.as_ref())?;
        loop {
            let temporary = temporary_path(&destination)?;
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(file) => {
                    return Ok(Self {
                        file,
                        publication: Publication {
                            destination,
                            temporary,
                            mode,
                        },
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// The file whole, with what its destination held beside its bytes, and closed; if durable, on
    /// disk. The destination still stands: a caller looks at it once more before
    /// [`SealedFile::replace`], as the sync is the slow part.
    pub fn seal(self) -> io::Result<SealedFile> {
        let Self { file, publication } = self;
        publication.seal(file)?;
        Ok(SealedFile { publication })
    }

    pub fn commit(self) -> io::Result<()> {
        self.seal()?.replace()
    }

    /// Commit under `destination`, in the same file system, in place of the one the file was made
    /// for: for a name known only once the bytes are.
    pub fn commit_as(mut self, destination: impl AsRef<Path>) -> io::Result<()> {
        self.publication.destination = link_target(destination.as_ref())?;
        self.commit()
    }
}

/// An [`AtomicFile`] whole and closed, not yet under its name. Dropping it removes the temporary
/// and keeps the destination.
#[derive(Debug)]
pub struct SealedFile {
    publication: Publication,
}

impl SealedFile {
    /// Put the file in its destination's place, in one step.
    pub fn replace(mut self) -> io::Result<()> {
        let publication = &mut self.publication;
        platform::replace(
            &publication.temporary,
            &publication.destination,
            publication.mode,
        )?;
        // Under its name now, so nothing is left to remove.
        publication.temporary.clear();
        if publication.mode == PublicationMode::Durable {
            let parent = publication
                .destination
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            platform::sync_parent(parent)?;
        }
        Ok(())
    }
}

impl Write for AtomicFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for AtomicFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

/// The destination name `name` is the temporary of, when it is one: what [`AtomicFile`] names its
/// temporary beside the destination, `<destination>.<process id>.<sequence>.tmp`.
pub fn temporary_destination(name: &str) -> Option<&str> {
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let (rest, sequence) = name.strip_suffix(".tmp")?.rsplit_once('.')?;
    let (destination, process) = rest.rsplit_once('.')?;
    (is_number(sequence) && is_number(process) && !destination.is_empty()).then_some(destination)
}

/// Whether `entry` is a temporary of [`AtomicFile`] that a killed process left, over a day before
/// `now`. One whose age cannot be read is not.
pub fn is_stale_temporary(entry: &DirEntry, now: SystemTime) -> bool {
    let name = entry.file_name();
    name.to_str().and_then(temporary_destination).is_some()
        && entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| {
                now.duration_since(modified)
                    .is_ok_and(|age| age > STALE_TEMPORARY)
            })
}

/// Remove each temporary in `dir` that a killed process left ([`is_stale_temporary`]): one listing,
/// and a folder that is not there holds none. Best effort, as no write needs the room: one that
/// cannot be listed or removed is logged and left.
pub fn sweep_stale_temporaries(dir: &Path, now: SystemTime) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::warn!(
                    path = %dir.display(),
                    error = %ErrorChain::new(&error),
                    "cannot list a folder for the temporaries of a killed run"
                );
            }
            return;
        }
    };
    for entry in entries.flatten() {
        if is_stale_temporary(&entry, now)
            && let Err(error) = fs::remove_file(entry.path())
        {
            tracing::warn!(
                path = %entry.path().display(),
                error = %ErrorChain::new(&error),
                "cannot remove a temporary of a killed run"
            );
        }
    }
}

/// The file `path` names: itself, or what a chain of links ends at, which need not exist.
fn link_target(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_path_buf();
    for _ in 0..=LINKS_MAX {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() => {
                let target = fs::read_link(&path)?;
                // An absolute target takes the whole path's place.
                path = path
                    .parent()
                    .map_or_else(|| target.clone(), |folder| folder.join(&target));
            }
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "too many links",
    ))
}

/// A name past [`NAME_BYTES_MAX`] with the suffix is cut to fit; the counter keeps two apart.
fn temporary_path(destination: &Path) -> io::Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let file_name = destination
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    let suffix = format!(".{}.{sequence}.tmp", process::id());
    let mut temp_name = if file_name.len() + suffix.len() <= NAME_BYTES_MAX {
        file_name.to_os_string()
    } else {
        let name = file_name.to_string_lossy();
        OsString::from(&name[..name.floor_char_boundary(NAME_BYTES_MAX - suffix.len())])
    };
    temp_name.push(suffix);
    Ok(destination.with_file_name(temp_name))
}

pub fn publish_bytes(
    path: impl AsRef<Path>,
    bytes: &[u8],
    mode: PublicationMode,
) -> io::Result<()> {
    publish(path, mode, |file| file.write_all(bytes))
}

/// Publish through [`AtomicFile`]. Durable writes sync the file before replacement and the
/// directory entry afterward. Rebuildable caches skip both barriers. The callback can read or map
/// its output before publication, and its error type carries I/O failures.
pub fn publish<E: From<io::Error>>(
    path: impl AsRef<Path>,
    mode: PublicationMode,
    write: impl FnOnce(&mut File) -> Result<(), E>,
) -> Result<(), E> {
    let mut file = AtomicFile::new(path, mode)?;
    write(&mut file.file)?;
    Ok(file.commit()?)
}

/// Refuse a destination this process may not write, and give `file` its mode and, if durable, what
/// else it holds ([`platform::carry_metadata`]). The mode is set only where it differs: a file
/// system that sets none refuses the call, whatever the mode.
fn prepare_destination(file: &File, destination: &Path, mode: PublicationMode) -> io::Result<()> {
    let metadata = match fs::metadata(destination) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    drop(OpenOptions::new().write(true).open(destination)?);
    let permissions = metadata.permissions();
    if file.metadata()?.permissions() != permissions {
        file.set_permissions(permissions)?;
    }
    if mode == PublicationMode::Durable {
        match File::open(destination) {
            Ok(from) => platform::carry_metadata(&from, file)?,
            // One this process may write and not read keeps its mode alone.
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
