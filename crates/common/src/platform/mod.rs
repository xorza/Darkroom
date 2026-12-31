//! Portable file, memory and system services. A missing capability returns a documented `None`,
//! so callers need no platform branches.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the one route to a system's own calls"
)]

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
use std::fs::{DirEntry, File, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use memmap2::Mmap;

use crate::fs::PublicationMode;

/// A file one run writes once and reads back through a map, deleted while it is open: on Unix it
/// is unlinked as soon as it is created and lives on in its map; on Windows it is deleted when
/// its last handle closes, and the map holds the handle. Nothing is left after a crash, and no
/// other run can open it.
#[derive(Debug)]
pub struct ScratchFile {
    file: File,
}

impl ScratchFile {
    /// A new file at `path`, created exclusively (an existing name fails with
    /// [`io::ErrorKind::AlreadyExists`]) and deleted while open.
    pub fn create_new(path: impl AsRef<Path>) -> io::Result<Self> {
        files::create_deleted(path.as_ref()).map(|file| Self { file })
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)
    }

    /// The file mapped back, with its handle kept open for `MappedFile::evict` when `eviction`
    /// allows it.
    pub fn map(self, eviction: Eviction) -> io::Result<MappedFile> {
        // SAFETY: the scratch file is this process's alone, and nothing writes it once it is
        // mapped.
        let map = unsafe { Mmap::map(&self.file) }?;
        let keep_handle = match eviction {
            Eviction::Never => files::SCRATCH_MAP_NEEDS_HANDLE,
            #[cfg(feature = "internals")]
            Eviction::Allowed => true,
        };
        Ok(MappedFile::new(map, keep_handle.then_some(self.file)))
    }
}

/// Whether a scratch map may have its pages dropped from the page cache on demand, which keeps
/// its file's handle open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eviction {
    /// A run's scratch: no handle held where the map does not need one.
    Never,
    #[cfg(feature = "internals")]
    Allowed,
}

#[derive(Debug)]
pub struct MappedFile {
    map: Mmap,
    /// The file under the map, held open where the map needs it (Windows deletes a scratch file
    /// when its last handle closes) and for a scratch opened to evict, as a page cache is dropped
    /// by file, not by mapping. `None` elsewhere, so a run holds no handle per plane.
    _handle: Option<File>,
}

impl MappedFile {
    /// # Safety
    ///
    /// Nothing changes the file while it is mapped; files written whole and replaced only by a
    /// rename meet this.
    pub unsafe fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = File::open(path)?;
        // SAFETY: the caller upholds this function's contract: nothing changes the file while it is
        // mapped.
        let map = unsafe { Mmap::map(&file) }?;
        Ok(Self::new(map, None))
    }

    /// The file `file` holds, mapped: for a writer that maps the handle it wrote through before
    /// the file takes its name, so a later replacement of the name is never read instead.
    ///
    /// # Safety
    ///
    /// As [`Self::open`]: nothing changes the file while it is mapped.
    pub unsafe fn of_file(file: &File) -> io::Result<Self> {
        // SAFETY: the caller upholds this function's contract: nothing changes the file while it is
        // mapped.
        let map = unsafe { Mmap::map(file) }?;
        Ok(Self::new(map, None))
    }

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

/// The host's memory, or less where the system confines the process (a Linux control group, a
/// Windows job object). macOS has no such limit to read.
#[derive(Debug, Clone, Copy)]
pub struct SystemMemory;

impl SystemMemory {
    /// The memory this process can allocate now: the host's free memory, or what the system still
    /// lets a process commit when that is less, as on Windows with a small page file.
    ///
    /// # Panics
    ///
    /// When the system gives no figure, as a Linux before 3.14 or one with no `/proc`: a zero
    /// would read as a full machine.
    pub fn available() -> u64 {
        os::available_memory()
    }

    /// The most memory this process can ever hold in RAM, one figure whatever runs beside it.
    ///
    /// # Panics
    ///
    /// When the system gives no figure, as a Linux with no `/proc`.
    pub fn total() -> u64 {
        os::total_memory()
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
    /// # Panics
    ///
    /// When the system gives no figure, as a Linux before 4.5 or one with no `/proc`.
    pub fn used() -> u64 {
        os::private_memory()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UserCache;

impl UserCache {
    /// The platform's user cache directory, from the environment `var` reads, with `app`
    /// beneath it: `$XDG_CACHE_HOME`, else `~/.cache`, on Linux; `~/Library/Caches` on macOS;
    /// `%LOCALAPPDATA%` on Windows; where none is stated, a disk-backed system directory.
    pub fn root(var: &dyn Fn(&str) -> Option<OsString>, app: &str) -> PathBuf {
        os::user_cache_root(&|name| {
            var(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        })
        .join(app)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FileSystem;

impl FileSystem {
    /// The type of the memory-backed file system `path` lies on (tmpfs, ramfs), where writing
    /// spends RAM; `None` on a disk, on a RAM disk made as a disk image, and on Windows, which
    /// lists none.
    #[cfg_attr(
        windows,
        expect(
            clippy::missing_const_for_fn,
            reason = "const where no such file system is listed, on Windows alone"
        )
    )]
    pub fn memory_backed(path: &Path) -> Option<String> {
        os::memory_backed(path)
    }

    /// The bytes this user may still write to the file system `path` lies on; `None` when no
    /// figure for it can be read. `path` must exist.
    pub fn free_space(path: &Path) -> Option<u64> {
        os::free_space(path)
    }
}

/// A file's id on its system while it is mounted: the device and inode on Unix, the volume serial
/// number and the 128-bit file id on Windows. Never persisted, as a remount can give the device
/// another number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileId {
    pub(crate) volume: u64,
    pub(crate) file: u128,
}

/// What one look at a file states: its metadata, and what Windows' metadata does not hold.
#[derive(Debug)]
pub(crate) struct Observed {
    pub(crate) metadata: Metadata,
    pub(crate) file_id: Option<FileId>,
    pub(crate) changed_ns: Option<i128>,
}

/// Replace `destination` with `source` in one step: a reader sees the old file or the new one.
pub(crate) fn replace(source: &Path, destination: &Path, mode: PublicationMode) -> io::Result<()> {
    files::replace(source, destination, mode)
}

pub(crate) fn rename_dir(source: &Path, destination: &Path) -> io::Result<()> {
    files::rename_dir(source, destination)
}

pub(crate) fn symlink(original: &Path, link: &Path) -> io::Result<()> {
    files::symlink(original, link)
}

pub(crate) fn symlink_dir(original: &Path, link: &Path) -> io::Result<()> {
    files::symlink_dir(original, link)
}

pub(crate) fn open_url(url: &str, on_failure: impl FnOnce(io::Error) + Send + 'static) {
    os::open_url(url, on_failure);
}

/// Join the console of the terminal that started this binary, where it would have none.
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

/// `file` on its disk, as far as the file system it lies on offers.
pub(crate) fn sync(file: &File) -> io::Result<()> {
    os::sync(file)
}

/// Give `to` what `from` holds beside its bytes and its mode, as far as its file system takes it
/// and this process may: the extended attributes, the ACL and the creation time on macOS; the
/// `user.*` attributes and the ACL on Linux, which sets no creation time; the creation time alone
/// on Windows, where the file takes its folder's inherited access rules and loses its named
/// streams. What is refused is passed over. The modification time is never touched: a conflict on
/// disk is told by it.
///
/// As Apple's `replaceItemAtURL` and Vim keep them. Refused: the mode alone, as Qt's `QSaveFile`
/// ([source](https://github.com/qt/qtbase/blob/dev/src/corelib/io/qsavefile.cpp)), which takes a
/// file's Finder tags and the people an ACL lets in from it with each save; writing in place, which
/// a crash leaves half done.
pub(crate) fn carry_metadata(from: &File, to: &File) -> io::Result<()> {
    os::carry_metadata(from, to)
}

/// The renames in `parent` on their disk, as far as the system offers: the published file is in
/// place already, so a folder that cannot be opened or synced is no failed save. An error of the
/// disk itself stays one.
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

/// The file `path` names, following a link.
pub(crate) fn observe(path: &Path) -> io::Result<Observed> {
    files::observe(path)
}

/// `entry` itself: a link is not followed.
pub(crate) fn observe_entry(entry: &DirEntry) -> io::Result<Observed> {
    files::observe_entry(entry)
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::ffi::OsString;
    use std::fs::Permissions;
    use std::path::{Path, PathBuf};

    use crate::platform::{FileSystem, MappedFile, ScratchFile, files, os};

    /// Every permission taken away from `path`, and the permissions it had; `None` on Windows.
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

    /// Whether a socket was made at `path`: never on Windows.
    #[cfg_attr(
        not(unix),
        expect(
            clippy::missing_const_for_fn,
            reason = "const where the system has no fixture, not on Unix"
        )
    )]
    pub(crate) fn make_socket(path: &Path) -> bool {
        files::internals::make_socket(path)
    }

    pub(crate) fn non_unicode_name(idx: u8) -> OsString {
        debug_assert!(idx < 128, "{idx} past the 128 names");
        files::internals::non_unicode_name(idx)
    }

    /// The name of each thread this process runs, empty for one with none. A thread that ends
    /// while the list is read may be left out.
    pub(crate) fn thread_names() -> Vec<String> {
        os::internals::thread_names()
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

        /// A temporary directory on disk: the system's (`%TMP%`, else `%TEMP%`, on Windows;
        /// `$TMPDIR`, else `/tmp`, elsewhere), else `/var/tmp` on Linux; `None` when both are
        /// memory-backed.
        pub(crate) fn disk_temp_dir() -> Option<PathBuf> {
            os::internals::disk_temp_dir()
        }
    }

    impl ScratchFile {
        /// Whether a scratch file keeps its name in its directory while open: on Windows, which
        /// deletes it as its last handle closes; not on Unix, which unlinks it at creation.
        pub const KEEPS_NAME: bool = files::internals::SCRATCH_KEEPS_NAME;
    }

    impl MappedFile {
        /// Whether [`Self::evict`] can drop a file's pages on this system: on Linux only. A bench
        /// of cold reads runs only where it can.
        pub const EVICTS: bool = os::internals::EVICTS;

        /// Drop the file's pages from the page cache, so the next read comes from the disk.
        /// `false` when a page stays, as on tmpfs, or where the system offers no way: the next
        /// read may come from memory.
        ///
        /// # Panics
        ///
        /// For a map not opened to evict, whose handle is gone (see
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
pub(crate) mod test_internals {
    use std::ffi::CStr;
    use std::fs::Permissions;
    use std::path::Path;
    use std::time::SystemTime;

    use crate::platform::{files, os};

    /// Whether `path` was given the creation time `time`: never on Linux, which has no call for it.
    pub(crate) fn set_created(path: &Path, time: SystemTime) -> bool {
        os::test_internals::set_created(path, time)
    }

    /// Whether `path` was given the extended attribute `name`: never on Windows, nor on a file
    /// system that holds none.
    pub(crate) fn set_attribute(path: &Path, name: &CStr, value: &[u8]) -> bool {
        os::test_internals::set_attribute(path, name, value)
    }

    /// The extended attribute `name` of `path`.
    pub(crate) fn attribute(path: &Path, name: &CStr) -> Vec<u8> {
        os::test_internals::attribute(path, name)
    }

    /// Permissions on `path` that a writable file holds and a new one does not take, and the
    /// permissions it then has; `None` where a writable file holds no others, as on Windows.
    pub(crate) fn set_uncommon_permissions(path: &Path) -> Option<Permissions> {
        files::test_internals::set_uncommon_permissions(path)
    }
}

#[cfg(test)]
mod tests {
    use common::TempDir;

    use crate::platform::{Eviction, FileSystem, ProcessMemory, ScratchFile, SystemMemory};

    const MIB: usize = 1 << 20;

    /// What is available moves from call to call, within a total that does not.
    #[test]
    fn memory_reports_a_figure_on_every_call() {
        let total = SystemMemory::total();
        for _ in 0..2 {
            let available = SystemMemory::available();
            assert!(available > MIB as u64);
            assert!(available <= total, "{available} of {total}");
            assert_eq!(SystemMemory::total(), total);
        }
    }

    /// A 64 MiB buffer counts once written, and the same bytes read through a map of a file do
    /// not. Half of them tells the two apart: the other tests of this process take far less.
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

    #[test]
    fn free_space_is_read_for_a_path_that_exists() {
        let dir = TempDir::new("free_space");
        assert!(FileSystem::free_space(dir.path()).is_some_and(|bytes| bytes > 0));
        assert_eq!(FileSystem::free_space(&dir.path().join("missing")), None);
    }
}
