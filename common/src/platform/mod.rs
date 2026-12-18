//! What differs between operating systems, behind one API that is the same on each: files a run
//! writes and reads back through a map, deleted while they are open; the memory the process can
//! allocate; the user's cache directory; the file systems a directory lies on; replacing a file
//! in one step, making a rename durable, and what the system states of a file beyond its length
//! and modification time.
//!
//! Each system's side is a file of its own, picked here and nowhere else: `linux`, `macos` and
//! `windows` for the system, `unix` and `windows` for how files behave, which the two Unix systems
//! share. A capability a system lacks is part of the API — a documented `None` — not a branch a
//! caller has to know about.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
use macos as os;
#[cfg(windows)]
use windows as os;

#[cfg(unix)]
use unix as files;
#[cfg(windows)]
use windows as files;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
compile_error!("common runs on Linux, macOS and Windows");

use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use memmap2::Mmap;

use crate::fs::PublicationMode;
use crate::fs::file_identity::FileId;

/// A file one run writes once and reads back through a map, deleted while it is open: on Unix it
/// is unlinked as soon as it is created, before any data goes in, and lives on in its map; on
/// Windows it is opened to be deleted when its last handle closes, and the map holds the handle.
/// Nothing is left for a later run after a crash, and no other run can open a file with no name.
#[derive(Debug)]
pub struct ScratchFile {
    file: File,
}

impl ScratchFile {
    /// A new file at `path`, created exclusively — an existing name fails with
    /// [`io::ErrorKind::AlreadyExists`] — and deleted while open.
    pub fn create_new(path: impl AsRef<Path>) -> io::Result<Self> {
        files::create_deleted(path.as_ref()).map(|file| Self { file })
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)
    }

    /// The file mapped back, with what keeps it alive for the map's life; its handle kept open
    /// for `MappedFile::evict` too when `eviction` allows it.
    pub fn map(self, eviction: Eviction) -> io::Result<MappedFile> {
        let map = unsafe { Mmap::map(&self.file) }?;
        let keep_handle = match eviction {
            Eviction::Never => files::SCRATCH_MAP_NEEDS_HANDLE,
            #[cfg(feature = "internals")]
            Eviction::Allowed => true,
        };
        Ok(MappedFile::new(map, keep_handle.then_some(self.file)))
    }
}

/// Whether a scratch map may have its pages dropped from the page cache on demand, which keeps its
/// file's handle open for as long as it lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eviction {
    /// A run's scratch: no handle held per plane where the map does not need one.
    Never,
    /// A bench of cold reads' scratch, which `MappedFile::evict` drops between passes.
    #[cfg(feature = "internals")]
    Allowed,
}

/// A file mapped into memory for reading, read front to back.
#[derive(Debug)]
pub struct MappedFile {
    map: Mmap,
    /// The file under the map, held open where the map needs it — Windows deletes a scratch file
    /// when its last handle closes — and for a scratch a bench of cold reads opens to evict, as a
    /// page cache is dropped by file, not by mapping. `None` elsewhere, so a run holds no handle
    /// per plane.
    _handle: Option<File>,
}

impl MappedFile {
    /// The named file at `path`, mapped.
    ///
    /// # Safety
    ///
    /// Nothing changes the file while it is mapped: a reader whose files are written whole under
    /// their names and replaced only by a rename meets this for every file it wrote.
    pub unsafe fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = File::open(path)?;
        let map = unsafe { Mmap::map(&file) }?;
        Ok(Self::new(map, None))
    }

    /// The file `file` holds, mapped: for a writer that maps the handle it wrote through before the
    /// file takes its name, so another writer that replaces the name later is never read instead.
    ///
    /// # Safety
    ///
    /// As [`Self::open`]: nothing changes the file while it is mapped.
    pub unsafe fn of_file(file: &File) -> io::Result<Self> {
        let map = unsafe { Mmap::map(file) }?;
        Ok(Self::new(map, None))
    }

    /// `map`, with the handle of its file kept while it lives when one is given.
    #[cfg_attr(
        not(unix),
        expect(
            clippy::missing_const_for_fn,
            reason = "const where the system takes no access advice, not on Unix"
        )
    )]
    fn new(map: Mmap, handle: Option<File>) -> Self {
        files::advise_sequential(&map);
        Self {
            map,
            _handle: handle,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.map
    }
}

/// The memory this process can allocate now: the host's available memory, or less where the
/// system confines the process — a Linux control group, a Windows job object. macOS has no such
/// limit to read.
#[derive(Debug, Clone, Copy)]
pub struct SystemMemory;

impl SystemMemory {
    /// Read once per run, against a decision every stage of the run keeps.
    ///
    /// # Panics
    ///
    /// When the system gives no figure, as a Linux before 3.14 or one with no `/proc`: a zero would
    /// read as a full machine.
    pub fn available() -> u64 {
        os::available_memory()
    }
}

/// The memory that is this process's alone, compressed or swapped out included, as Chromium counts
/// a process's [private
/// footprint](https://chromium.googlesource.com/chromium/src/+/HEAD/services/resource_coordinator/memory_instrumentation/queued_request_dispatcher.cc):
/// the physical footprint on macOS, the anonymous and swapped pages on Linux, the commit charge on
/// Windows. Refused: the resident set, which counts each mapped file's pages, the system's to drop
/// at will, and leaves out what was compressed or swapped.
#[derive(Debug, Clone, Copy)]
pub struct ProcessMemory;

impl ProcessMemory {
    /// The bytes now.
    ///
    /// # Panics
    ///
    /// When the system gives no figure, as a Linux before 4.5 or one with no `/proc`.
    pub fn used() -> u64 {
        os::private_memory()
    }
}

/// The user's cache directory.
#[derive(Debug, Clone, Copy)]
pub struct UserCache;

impl UserCache {
    /// The platform's user cache directory, from the environment `var` reads, with `app`
    /// beneath it: `$XDG_CACHE_HOME`, else `~/.cache`, on Linux; `~/Library/Caches` on macOS;
    /// `%LOCALAPPDATA%` on Windows; where none is stated, a disk-backed directory of the system's.
    pub fn root(var: &dyn Fn(&str) -> Option<OsString>, app: &str) -> PathBuf {
        os::user_cache_root(&|name| {
            var(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        })
        .join(app)
    }
}

/// The file system a directory lies on.
#[derive(Debug, Clone, Copy)]
pub struct FileSystem;

impl FileSystem {
    /// The type of the memory-backed file system `path` lies on — tmpfs, ramfs — where writing
    /// spends RAM rather than disk; `None` on a disk, or where the system has no table of mounts
    /// to read, as macOS and Windows have none.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(
            clippy::missing_const_for_fn,
            reason = "const where there is no table to read, not on Linux"
        )
    )]
    pub fn memory_backed(path: &Path) -> Option<String> {
        os::memory_backed(path)
    }

    /// The bytes this user may still write to the file system `path` lies on; `None` when no
    /// figure for that file system can be read, rather than another's. `path` must exist.
    pub fn free_space(path: &Path) -> Option<u64> {
        os::free_space(path)
    }
}

/// What the system states of a file beside its length and modification time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Stated {
    pub(crate) file_id: Option<FileId>,
    pub(crate) changed_ns: Option<i128>,
}

/// A file's metadata and what the system states of it beside, read together.
#[derive(Debug)]
pub(crate) struct Observed {
    pub(crate) metadata: Metadata,
    pub(crate) stated: Stated,
}

/// Replace `destination` with `source` in one step: a reader sees the old file or the new one.
pub(crate) fn replace(source: &Path, destination: &Path, mode: PublicationMode) -> io::Result<()> {
    files::replace(source, destination, mode)
}

/// A link at `link` to the file `original`.
pub(crate) fn symlink(original: &Path, link: &Path) -> io::Result<()> {
    files::symlink(original, link)
}

/// A link at `link` to the folder `original`.
pub(crate) fn symlink_dir(original: &Path, link: &Path) -> io::Result<()> {
    files::symlink_dir(original, link)
}

/// Open `url` with the program the desktop opens it with, leaving that program running.
pub(crate) fn open_url(url: &str, on_failure: impl FnOnce(io::Error) + Send + 'static) {
    os::open_url(url, on_failure);
}

/// Join the console of the terminal that started this binary, where it would have none: Windows.
#[cfg_attr(
    not(windows),
    expect(
        clippy::missing_const_for_fn,
        reason = "const where there is nothing to join, not on Windows"
    )
)]
pub(crate) fn attach_parent_console() {
    os::attach_parent_console();
}

/// Make the renames in `parent` durable, where the system needs a directory synced for that.
#[cfg_attr(
    not(unix),
    expect(
        clippy::missing_const_for_fn,
        reason = "const where no directory is synced, not on Unix"
    )
)]
pub(crate) fn sync_parent(parent: &Path) -> io::Result<()> {
    files::sync_parent(parent)
}

/// What `metadata` states beside length and modification time, on a system whose metadata holds
/// it: Unix's does, Windows' does not.
pub(crate) fn stated(metadata: &Metadata) -> Stated {
    files::stated(metadata)
}

/// The file `path` names, following a link, with everything the system states of it.
pub(crate) fn observe(path: &Path) -> io::Result<Observed> {
    files::observe(path)
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::ffi::OsString;
    use std::fs::Permissions;
    use std::path::{Path, PathBuf};

    use crate::platform::{FileSystem, MappedFile, ScratchFile, files, os};

    /// Every permission taken away from `path`, and the permissions it had, to restore; `None`
    /// where the system has no such fixture, as Windows.
    #[cfg_attr(
        not(unix),
        expect(
            clippy::missing_const_for_fn,
            reason = "const where the system has no fixture, not on Unix"
        )
    )]
    pub(crate) fn take_permissions(path: &Path) -> Option<Permissions> {
        files::internals::take_permissions(path)
    }

    /// See `common::internals::non_unicode_name`.
    pub(crate) fn non_unicode_name(idx: u8) -> OsString {
        debug_assert!(idx < 128, "{idx} past the 128 names");
        files::internals::non_unicode_name(idx)
    }

    /// The name of each thread this process runs, empty for one with none. A thread that ends while
    /// the list is read may be left out.
    pub(crate) fn thread_names() -> Vec<String> {
        os::internals::thread_names()
    }

    /// Whether `Metadata` holds what [`Stated`] carries, the file's id and change time, which
    /// [`FileIdentity::from_metadata`] reads.
    ///
    /// [`Stated`]: crate::platform::Stated
    /// [`FileIdentity::from_metadata`]: crate::FileIdentity::from_metadata
    #[cfg(test)]
    pub(crate) const METADATA_HOLDS_STATED: bool = files::internals::METADATA_HOLDS_STATED;

    /// Permissions on `path` that a writable file holds and a new one does not take, and the
    /// permissions it then has; `None` where a writable file holds no others, as on Windows.
    #[cfg(test)]
    #[cfg_attr(
        not(unix),
        expect(
            clippy::missing_const_for_fn,
            reason = "const where the system has no such permissions, not on Unix"
        )
    )]
    pub(crate) fn set_uncommon_permissions(path: &Path) -> Option<Permissions> {
        files::internals::set_uncommon_permissions(path)
    }

    impl FileSystem {
        /// Whether this process may make a link in `dir`: always on Unix; on Windows only in
        /// Developer Mode or elevated.
        #[cfg_attr(
            unix,
            expect(
                clippy::missing_const_for_fn,
                reason = "const where a link needs no privilege, on Unix"
            )
        )]
        pub fn symlinks_allowed(dir: &Path) -> bool {
            files::internals::symlinks_allowed(dir)
        }

        /// A temporary directory on disk: the system's — `%TMP%`, else `%TEMP%`, on Windows;
        /// `$TMPDIR`, else `/tmp`, on macOS and Linux — else `/var/tmp` on Linux; `None` when
        /// both are memory-backed.
        pub(crate) fn disk_temp_dir() -> Option<PathBuf> {
            os::internals::disk_temp_dir()
        }
    }

    impl ScratchFile {
        /// Whether a scratch file keeps its name in its directory while it is open: not on Unix,
        /// which unlinks it as it is created; on Windows, which deletes it as its last handle
        /// closes.
        pub const KEEPS_NAME: bool = files::internals::SCRATCH_KEEPS_NAME;
    }

    impl MappedFile {
        /// Whether [`Self::evict`] can drop a file's pages on this system: on Linux, not on macOS
        /// or Windows here. A bench of cold reads runs only where it can.
        pub const EVICTS: bool = os::internals::EVICTS;

        /// Drop the file's pages from the page cache, so the next read comes from the disk: what a
        /// bench of cold reads does between passes. `false` when a page stays, as on tmpfs, or
        /// where the system offers no way, as macOS and Windows here: the next read may come from
        /// memory.
        ///
        /// # Panics
        ///
        /// For a map not opened to evict: its handle is gone (see
        /// `RunScratch::create_evictable`).
        #[expect(
            clippy::used_underscore_binding,
            reason = "the handle lives for the map's life; an eviction is the one read of it"
        )]
        #[cfg_attr(
            not(target_os = "linux"),
            expect(
                clippy::missing_const_for_fn,
                reason = "const only where the system offers no eviction and the call does nothing"
            )
        )]
        pub fn evict(&self) -> bool {
            let file = self
                ._handle
                .as_ref()
                .expect("a map opened to evict keeps its file's handle");
            os::internals::evict(&self.map, file)
        }

        /// The share of the file's pages in memory; `None` where the system does not say.
        #[cfg_attr(
            not(target_os = "linux"),
            expect(
                clippy::missing_const_for_fn,
                reason = "const only where the system does not say and the call does nothing"
            )
        )]
        pub fn resident_share(&self) -> Option<f64> {
            os::internals::resident_share(&self.map)
        }
    }
}

#[cfg(test)]
mod tests {
    use common::TempDir;

    use crate::platform::{Eviction, FileSystem, ProcessMemory, ScratchFile, SystemMemory};

    const MIB: usize = 1 << 20;

    /// Every reading gives a figure, and the machine has more than one page to give.
    #[test]
    fn available_memory_reports_a_figure_on_every_call() {
        for _ in 0..2 {
            assert!(SystemMemory::available() > MIB as u64);
        }
    }

    /// A buffer of 64 MiB counts once it is written, and the same bytes read through a map of a
    /// file do not. Half of them tells the two apart: the other tests of this process take and free
    /// far less.
    #[test]
    fn private_memory_counts_a_buffer_and_not_a_mapped_file() {
        let half = 32 * MIB as u64;
        let before = ProcessMemory::used();
        let buffer = vec![0xA5u8; 64 * MIB];
        let held = ProcessMemory::used();
        assert!(held > before + half, "{before} then {held}");

        let dir = TempDir::new("private_memory");
        let mut file = ScratchFile::create_new(dir.path().join("plane")).unwrap();
        file.write_all(&buffer).unwrap();
        drop(buffer);
        let before = ProcessMemory::used();
        let map = file.map(Eviction::Never).unwrap();
        let sum: u64 = map.bytes().iter().map(|&byte| u64::from(byte)).sum();
        assert_eq!(sum, 0xA5 * 64 * MIB as u64);
        let mapped = ProcessMemory::used();
        assert!(mapped < before + half, "{before} then {mapped}");
    }

    /// A folder and a file in it lie on one disk, and a path with nothing there on none.
    #[test]
    fn free_space_is_read_for_a_path_that_exists() {
        let dir = TempDir::new("free_space");
        assert!(FileSystem::free_space(dir.path()).is_some_and(|bytes| bytes > 0));
        assert_eq!(FileSystem::free_space(&dir.path().join("missing")), None);
    }
}
