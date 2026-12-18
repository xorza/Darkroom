//! Linux: `/proc` states the host's memory and the process's, control groups bound the latter,
//! `mountinfo` names the file systems and `statvfs` their free space, the XDG base directories name
//! the cache, and `xdg-open` opens a URL.

mod cgroup_memory;
mod mount_table;

use std::ffi::CString;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::platform::linux::cgroup_memory::CgroupMemory;
use crate::platform::linux::mount_table::MountTable;
use crate::platform::unix;

/// Nothing to join: a binary here is never cut off from its terminal.
pub(super) const fn attach_parent_console() {}

/// Open `url` with `xdg-open`, which the desktop's own handlers answer.
pub(super) fn open_url(url: &str, on_failure: impl FnOnce(io::Error) + Send + 'static) {
    unix::spawn_detached("xdg-open", [url], on_failure);
}

/// The host's available memory, or less where this process's control groups leave less.
pub(super) fn available_memory() -> u64 {
    let [host] = proc_sizes("/proc/meminfo", ["MemAvailable"]);
    CgroupMemory::of_process(&MountTable::read())
        .and_then(|groups| groups.available())
        .map_or(host, |groups| host.min(groups))
}

/// The process's anonymous pages, in memory and in swap. `status` is off by a few pages a thread,
/// which `smaps_rollup` is not, at the cost of a walk of every page table
/// ([proc_pid_statm(5)](https://man7.org/linux/man-pages/man5/proc_pid_statm.5.html)).
pub(super) fn private_memory() -> u64 {
    let [anonymous, swapped] = proc_sizes("/proc/self/status", ["RssAnon", "VmSwap"]);
    anonymous + swapped
}

/// The sizes the lines `keys` of the `/proc` file `path` state, in bytes.
fn proc_sizes<const N: usize>(path: &str, keys: [&str; N]) -> [u64; N] {
    let text = fs::read_to_string(path).unwrap_or_else(|error| panic!("read {path}: {error}"));
    keys.map(|key| size_in(&text, key).unwrap_or_else(|| panic!("{path} states no {key}")))
}

/// The bytes the line `key` of `text` states: `key:`, a count, `kB`, which is 1024 bytes here.
fn size_in(text: &str, key: &str) -> Option<u64> {
    let size = text
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?;
    let kib: u64 = size.trim().strip_suffix(" kB")?.parse().ok()?;
    Some(kib * 1024)
}

/// The blocks a user with no privilege may still take, by `statvfs`; `None` for a file system of no
/// blocks, as `/proc`.
pub(super) fn free_space(path: &Path) -> Option<u64> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stated = MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stated.as_mut_ptr()) } != 0 {
        return None;
    }
    let stated = unsafe { stated.assume_init() };
    (stated.f_blocks > 0).then(|| stated.f_bavail * stated.f_frsize)
}

/// The disk-backed directory every Linux system has: `file-hierarchy(7)` names it the place for
/// larger temporary files, and the FHS keeps it across reboots.
const VAR_TMP: &str = "/var/tmp";

/// `$XDG_CACHE_HOME` when absolute, as the XDG specification says, else `~/.cache`, else
/// [`VAR_TMP`].
pub(super) fn user_cache_root(var: &dyn Fn(&str) -> Option<PathBuf>) -> PathBuf {
    var("XDG_CACHE_HOME")
        .or_else(|| var("HOME").map(|home| home.join(".cache")))
        .unwrap_or_else(|| PathBuf::from(VAR_TMP))
}

/// The memory-backed file system `path` lies on, from this process's `mountinfo`.
pub(super) fn memory_backed(path: &Path) -> Option<String> {
    memory_backed_in(&MountTable::read(), path)
}

/// The memory-backed file system `path` lies on among `mounts`.
fn memory_backed_in(mounts: &MountTable, path: &Path) -> Option<String> {
    mounts
        .mount_of(path)
        .filter(|mount| mount.is_memory_backed())
        .map(|mount| mount.filesystem.clone())
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::env;
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::fd::AsRawFd;
    use std::path::PathBuf;

    use memmap2::Mmap;

    use crate::fs;
    use crate::platform::linux::mount_table::MountTable;
    use crate::platform::linux::{VAR_TMP, memory_backed_in};

    /// The system's temporary directory, else [`VAR_TMP`], whichever resolves first to a directory
    /// on disk by this process's `mountinfo`: `/tmp` is tmpfs on current Linux distributions. Resolved, as
    /// the mount a link leads to is the one written to.
    pub(crate) fn disk_temp_dir() -> Option<PathBuf> {
        let resolved = [env::temp_dir(), PathBuf::from(VAR_TMP)]
            .into_iter()
            .filter_map(|dir| fs::canonicalize(dir).ok());
        first_on_disk(&MountTable::read(), resolved)
    }

    /// The `comm` of each task of this process, which is never empty
    /// ([proc_pid_comm(5)](https://man7.org/linux/man-pages/man5/proc_pid_comm.5.html)).
    pub(crate) fn thread_names() -> Vec<String> {
        fs::read_dir("/proc/self/task")
            .expect("/proc lists this process's threads")
            .filter_map(|task| {
                let comm = task.ok()?.path().join("comm");
                // Gone for a thread that ended since the list.
                let name = fs::read(comm).ok()?;
                Some(String::from_utf8_lossy(name.trim_ascii_end()).into_owned())
            })
            .collect()
    }

    /// The first of `dirs` not memory-backed among `mounts`.
    pub(super) fn first_on_disk(
        mounts: &MountTable,
        dirs: impl IntoIterator<Item = PathBuf>,
    ) -> Option<PathBuf> {
        dirs.into_iter()
            .find(|dir| memory_backed_in(mounts, dir).is_none())
    }

    /// [`evict`] drops a file's pages by `POSIX_FADV_DONTNEED`.
    pub(crate) const EVICTS: bool = true;

    /// The page size, in bytes.
    fn page_size() -> usize {
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(size).expect("the page size is positive")
    }

    /// Drop the pages of `file`, which `map` maps, from the page cache, as `vmtouch -e` does:
    /// `fdatasync` cleans them, `MADV_DONTNEED` takes them out of this process's map, which reads
    /// the file again on its next touch, and `POSIX_FADV_DONTNEED` drops every clean page no map
    /// holds, draining each CPU's batch of pages not yet on the LRU first. `MADV_PAGEOUT` alone
    /// misses the pages still in such a batch, and a file just written holds many. Whether no page
    /// is left in memory after, by `mincore`: a file on tmpfs, whose pages are the file, keeps
    /// every one while each call succeeds.
    pub(crate) fn evict(map: &Mmap, file: &File) -> bool {
        if map.is_empty() {
            return true;
        }
        // A failed call leaves pages in memory, which the count after reports.
        file.sync_data().ok();
        let start = map.as_ptr().cast::<c_void>().cast_mut();
        unsafe { libc::madvise(start, map.len(), libc::MADV_DONTNEED) };
        unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        resident_share(map) == Some(0.0)
    }

    /// The share of `map`'s pages in memory, by `mincore`; `None` when the call fails.
    pub(crate) fn resident_share(map: &Mmap) -> Option<f64> {
        let pages = map.len().div_ceil(page_size());
        if pages == 0 {
            return Some(1.0);
        }
        let mut residency = vec![0u8; pages];
        let start = map.as_ptr().cast::<c_void>().cast_mut();
        let answered = unsafe { libc::mincore(start, map.len(), residency.as_mut_ptr()) } == 0;
        answered
            .then(|| residency.iter().filter(|&&page| page & 1 == 1).count() as f64 / pages as f64)
    }
}

#[cfg(test)]
mod tests;
