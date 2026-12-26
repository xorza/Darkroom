//! macOS: the kernel's page counts, the memory installed and the process's footprint, no limit on a
//! process's memory to read, a volume's capacity and file system, a sync to the disk's platter where
//! one is offered, and `open` for a URL.

use std::ffi::{CStr, CString};
use std::fs::{File, FileTimes};
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd as _;
use std::os::macos::fs::FileTimesExt as _;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};
use std::{io, process};

use objc2_core_foundation::{
    CFNumber, CFRetained, CFString, CFType, CFURL,
    kCFURLVolumeAvailableCapacityForImportantUsageKey, kCFURLVolumeAvailableCapacityKey,
};

use crate::platform::unix;

pub(super) const fn attach_parent_console() {}

pub(super) fn open_url(url: &str, on_failure: impl FnOnce(io::Error) + Send + 'static) {
    unix::spawn_detached("open", [url], on_failure);
}

/// `F_FULLFSYNC`, which `File::sync_all` is here, and plain `fsync` where the file system has no
/// such request, as Go's `File.Sync`
/// ([source](https://github.com/golang/go/blob/master/src/internal/poll/fd_fsync_darwin.go)).
/// Refused: `fsync` after any error, which would call a lost write a save.
pub(super) fn sync(file: &File) -> io::Result<()> {
    match file.sync_all() {
        Err(error) if refuses_full_sync(&error) => {}
        synced => return synced,
    }
    loop {
        // SAFETY: the descriptor is `file`'s, open while it is borrowed.
        if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Refused: `COPYFILE_STAT`, which copies the modification time too; `exchangedata`, which APFS
/// does not support; `replaceItemAtURL`, which needs the Objective-C runtime for the same result.
pub(super) fn carry_metadata(from: &File, to: &File) -> io::Result<()> {
    // Apart, so an ACL the file system refuses does not cost the attributes.
    for what in [libc::COPYFILE_ACL, libc::COPYFILE_XATTR] {
        // SAFETY: the descriptors are the two files', open while they are borrowed, and a null
        // state is one the call makes for itself.
        let answer =
            unsafe { libc::fcopyfile(from.as_raw_fd(), to.as_raw_fd(), ptr::null_mut(), what) };
        if answer != 0 {
            pass_over_refusal(Err(io::Error::last_os_error()))?;
        }
    }
    // A file system that states no creation time has none to carry.
    let Ok(created) = from.metadata()?.created() else {
        return Ok(());
    };
    pass_over_refusal(to.set_times(FileTimes::new().set_created(created)))
}

fn pass_over_refusal(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if unix::refuses_metadata(&error) => Ok(()),
        carried => carried,
    }
}

/// An SMB share answers `ENOTSUP`, a WebDAV one `ENOTTY`.
fn refuses_full_sync(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOTSUP | libc::ENOTTY | libc::EINVAL)
    )
}

unsafe extern "C" {
    /// The size of the pages [`libc::host_statistics64`] counts, which a translated process's
    /// own page size is not.
    static vm_kernel_page_size: libc::vm_size_t;

    fn mach_port_deallocate(
        task: libc::mach_port_t,
        name: libc::mach_port_t,
    ) -> libc::kern_return_t;
}

/// `kern.memorystatus_vm_pressure_level`: 1, 2 and 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pressure {
    Normal,
    Warning,
    Critical,
}

fn pressure() -> Pressure {
    let mut level: libc::c_int = 0;
    let mut len = size_of_val(&level);
    // SAFETY: the name is a nul-terminated string, `level` a local of the size `len` states, which
    // the call fills, and no new value is set.
    let answer = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&raw mut level).cast(),
            &raw mut len,
            ptr::null_mut(),
            0,
        )
    };
    assert_eq!(answer, 0, "sysctl gave no memory pressure level");
    assert_eq!(len, size_of_val(&level), "a pressure level is an int");
    match level {
        1 => Pressure::Normal,
        2 => Pressure::Warning,
        4 => Pressure::Critical,
        _ => panic!("an unknown memory pressure level {level}"),
    }
}

/// The pages the system can hand out without taking any from a program: the free, the file-backed
/// and the purgeable ones, XNU's own [available page
/// count](https://github.com/apple-oss-distributions/xnu/blob/main/doc/vm/memorystatus_notify.md)
/// but for the secluded ones, near Linux's `MemAvailable`. Under pressure the file-backed ones do
/// not count: XNU keeps a floor under the file cache and compresses programs' pages first
/// ([`vm_pageout.c`](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/vm/vm_pageout.c)),
/// so the sum alone would not fall in time. Refused: active and inactive pages, which hold what
/// programs use.
const fn reclaimable_pages(counts: &libc::vm_statistics64, pressure: Pressure) -> u64 {
    let unused = counts.free_count as u64 + counts.purgeable_count as u64;
    match pressure {
        Pressure::Normal => unused + counts.external_page_count as u64,
        Pressure::Warning | Pressure::Critical => unused,
    }
}

pub(super) fn available_memory() -> u64 {
    let mut counts = MaybeUninit::<libc::vm_statistics64>::uninit();
    let mut len = libc::HOST_VM_INFO64_COUNT;
    #[expect(
        deprecated,
        reason = "libc points to a crate of its own for Mach, for two calls here"
    )]
    // SAFETY: `counts` is a local of the size `len` states, which the call fills, and the host
    // port it reads through is released after.
    let answer = unsafe {
        let host = libc::mach_host_self();
        let answer = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            counts.as_mut_ptr().cast(),
            &raw mut len,
        );
        mach_port_deallocate(libc::mach_task_self(), host);
        answer
    };
    assert_eq!(
        answer,
        libc::KERN_SUCCESS,
        "host_statistics64 gave no page counts"
    );
    // SAFETY: `host_statistics64` returned success, so it filled `counts`.
    let counts = unsafe { counts.assume_init() };
    let pages = reclaimable_pages(&counts, pressure());
    // SAFETY: `vm_kernel_page_size` is set by the system before the program starts and never
    // written after.
    pages * unsafe { vm_kernel_page_size } as u64
}

pub(super) fn total_memory() -> u64 {
    let mut bytes = 0_u64;
    let mut len = size_of_val(&bytes);
    // SAFETY: the name is a nul-terminated string, `bytes` a local of the size `len` states, which
    // the call fills, and no new value is set.
    let answer = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut bytes).cast(),
            &raw mut len,
            ptr::null_mut(),
            0,
        )
    };
    assert_eq!(answer, 0, "sysctl gave no hw.memsize");
    assert_eq!(len, size_of_val(&bytes), "hw.memsize is 64 bits");
    bytes
}

pub(super) fn private_memory() -> u64 {
    let mut usage = MaybeUninit::<libc::rusage_info_v0>::uninit();
    let pid = i32::try_from(process::id()).expect("a process id is positive");
    let answer =
        // SAFETY: `usage` is a local of the size `RUSAGE_INFO_V0` names, which the call fills.
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, usage.as_mut_ptr().cast()) };
    assert_eq!(answer, 0, "proc_pid_rusage reads the process that calls it");
    // SAFETY: `proc_pid_rusage` returned 0, so it filled `usage`.
    unsafe { usage.assume_init() }.ri_phys_footprint
}

/// What the volume `path` lies on can hold of what the user asks to keep, with the files the system
/// would clear for it, as purgeable ones, counted free
/// ([checking volume storage capacity](https://developer.apple.com/documentation/foundation/checking-volume-storage-capacity)).
/// A volume that states none, as one that is not the system's, has its plain free space. Refused:
/// `statvfs`, which leaves the purgeable files out and would refuse a stack that fits.
pub(super) fn free_space(path: &Path) -> Option<u64> {
    let url = CFURL::from_file_path(path)?;
    // SAFETY: the key is an immutable CoreFoundation constant.
    volume_size(&url, unsafe {
        kCFURLVolumeAvailableCapacityForImportantUsageKey
    })
    .filter(|&bytes| bytes != 0)
    // SAFETY: the key is an immutable CoreFoundation constant.
    .or_else(|| volume_size(&url, unsafe { kCFURLVolumeAvailableCapacityKey }))
}

fn volume_size(url: &CFURL, key: Option<&CFString>) -> Option<u64> {
    let mut value: *mut CFType = ptr::null_mut();
    // SAFETY: `value` is a local the call writes an owned (+1) reference or null into, and no error
    // is asked for.
    unsafe { url.resource_property_for_key(key, (&raw mut value).cast(), ptr::null_mut()) }
        .then_some(())?;
    // SAFETY: a non-null `value` is an owned (+1) reference, which `CFRetained` now releases.
    let value = unsafe { CFRetained::from_raw(NonNull::new(value)?) };
    let bytes = value.downcast::<CFNumber>().ok()?.as_i64()?;
    u64::try_from(bytes).ok()
}

pub(super) fn user_cache_root(var: &dyn Fn(&str) -> Option<PathBuf>) -> PathBuf {
    var("HOME").map_or_else(
        || PathBuf::from("/var/tmp"),
        |home| home.join("Library/Caches"),
    )
}

/// `mount_tmpfs` makes the one such file system; a RAM disk is a disk image, which the system does
/// not list as memory.
pub(super) fn memory_backed(path: &Path) -> Option<String> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the path is a live nul-terminated string, and `stats` a local the call fills.
    let answer = unsafe { libc::statfs(path.as_ptr(), stats.as_mut_ptr()) };
    if answer != 0 {
        return None;
    }
    // SAFETY: `statfs` returned 0, so it filled `stats`.
    let stats = unsafe { stats.assume_init() };
    // SAFETY: the system nul-terminates `f_fstypename`.
    memory_backed_type(unsafe { CStr::from_ptr(stats.f_fstypename.as_ptr()) })
}

fn memory_backed_type(name: &CStr) -> Option<String> {
    (name == c"tmpfs").then(|| "tmpfs".to_owned())
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::ffi::CStr;
    use std::fs::File;
    use std::mem::MaybeUninit;
    use std::path::PathBuf;
    use std::{env, process};

    use memmap2::Mmap;

    /// `PROC_PIDLISTTHREADS` of XNU's `sys/proc_info.h`, which libc leaves out: the handle of each
    /// thread, which `PROC_PIDTHREADINFO` takes.
    const PROC_PIDLISTTHREADS: libc::c_int = 6;

    fn proc_pidinfo<T>(flavor: libc::c_int, arg: u64, buffer: &mut [MaybeUninit<T>]) -> usize {
        let pid = i32::try_from(process::id()).expect("a process id is positive");
        let size = i32::try_from(size_of_val(buffer)).expect("a list of threads is short");
        let written =
            // SAFETY: `buffer` holds `size` bytes, which the call fills at most.
            unsafe { libc::proc_pidinfo(pid, flavor, arg, buffer.as_mut_ptr().cast(), size) };
        usize::try_from(written).unwrap_or(0)
    }

    pub(crate) fn thread_names() -> Vec<String> {
        // The call fills what it is given and does not say that more is left, so a full buffer is
        // read again at twice the size.
        let mut handles = vec![MaybeUninit::<u64>::uninit(); 64];
        let count = loop {
            let len = proc_pidinfo(PROC_PIDLISTTHREADS, 0, &mut handles);
            assert_ne!(len, 0, "proc_pidinfo lists the threads of its own process");
            if len < size_of_val(handles.as_slice()) {
                break len / size_of::<u64>();
            }
            handles.resize(handles.len() * 2, MaybeUninit::uninit());
        };
        handles[..count]
            .iter()
            .filter_map(|handle| {
                let mut info = [MaybeUninit::<libc::proc_threadinfo>::uninit()];
                // SAFETY: `PROC_PIDLISTTHREADS` wrote the first `count` handles.
                let handle = unsafe { handle.assume_init() };
                // Nothing for a thread that ended since the list.
                let len = proc_pidinfo(libc::PROC_PIDTHREADINFO, handle, &mut info);
                (len == size_of::<libc::proc_threadinfo>()).then(|| {
                    // SAFETY: `proc_pidinfo` wrote a whole `proc_threadinfo`, as the length check
                    // above says.
                    let name = unsafe { info[0].assume_init_ref() }.pth_name;
                    // SAFETY: the system nul-terminates `pth_name`.
                    unsafe { CStr::from_ptr(name.as_ptr()) }
                        .to_string_lossy()
                        .into_owned()
                })
            })
            .collect()
    }

    pub(crate) const EVICTS: bool = false;

    pub(crate) const fn evict(_map: &Mmap, _file: &File) -> bool {
        false
    }

    pub(crate) const fn resident_share(_map: &Mmap) -> Option<f64> {
        None
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "the API is the same on every system, and Linux can find no directory on disk"
    )]
    pub(crate) fn disk_temp_dir() -> Option<PathBuf> {
        Some(env::temp_dir())
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::ffi::CStr;
    use std::fs::{File, FileTimes};
    use std::io;
    use std::os::fd::AsRawFd as _;
    use std::os::macos::fs::FileTimesExt as _;
    use std::path::Path;
    use std::time::SystemTime;

    pub(crate) fn set_created(path: &Path, time: SystemTime) -> bool {
        File::open(path)
            .unwrap()
            .set_times(FileTimes::new().set_created(time))
            .unwrap();
        true
    }

    pub(crate) fn set_attribute(path: &Path, name: &CStr, value: &[u8]) -> bool {
        let file = File::open(path).unwrap();
        // SAFETY: the name is nul-terminated, and `value` holds the length stated.
        let answer = unsafe {
            libc::fsetxattr(
                file.as_raw_fd(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        assert_eq!(answer, 0, "{}", io::Error::last_os_error());
        true
    }

    pub(crate) fn attribute(path: &Path, name: &CStr) -> Vec<u8> {
        let file = File::open(path).unwrap();
        let mut value = vec![0; 256];
        // SAFETY: the name is nul-terminated, and `value` holds the length stated.
        let len = unsafe {
            libc::fgetxattr(
                file.as_raw_fd(),
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        let len = usize::try_from(len).unwrap_or_else(|_| panic!("{}", io::Error::last_os_error()));
        value.truncate(len);
        value
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::io;
    use std::mem::MaybeUninit;
    use std::path::{Path, PathBuf};

    use crate::platform::macos::{
        Pressure, memory_backed_type, reclaimable_pages, refuses_full_sync,
    };
    use crate::platform::{FileSystem, UserCache};

    #[test]
    fn only_a_refusal_of_the_request_falls_back_to_a_plain_sync() {
        for (code, refuses) in [
            (libc::ENOTSUP, true),
            (libc::ENOTTY, true),
            (libc::EINVAL, true),
            (libc::EIO, false),
            (libc::ENOSPC, false),
            (libc::EACCES, false),
        ] {
            let error = io::Error::from_raw_os_error(code);
            assert_eq!(refuses_full_sync(&error), refuses, "{error}");
        }
    }

    /// Memory in use is not available: of 500 active, 300 inactive, 50 free, 200 file-backed and 10
    /// purgeable pages, 50 + 200 + 10 are, and 50 + 10 under pressure.
    #[test]
    fn available_memory_leaves_out_what_programs_use() {
        // SAFETY: a struct of integers, for which zeros are a value.
        let mut counts = unsafe { MaybeUninit::<libc::vm_statistics64>::zeroed().assume_init() };
        counts.active_count = 500;
        counts.inactive_count = 300;
        counts.free_count = 50;
        counts.external_page_count = 200;
        counts.purgeable_count = 10;
        for (pressure, pages) in [
            (Pressure::Normal, 260),
            (Pressure::Warning, 60),
            (Pressure::Critical, 60),
        ] {
            assert_eq!(reclaimable_pages(&counts, pressure), pages, "{pressure:?}");
        }
    }

    #[test]
    fn tmpfs_alone_is_memory() {
        assert_eq!(memory_backed_type(c"tmpfs").as_deref(), Some("tmpfs"));
        assert_eq!(memory_backed_type(c"apfs"), None);
        assert_eq!(memory_backed_type(c"smbfs"), None);
        assert_eq!(FileSystem::memory_backed(Path::new("/")), None);
    }

    #[test]
    fn the_cache_follows_macos() {
        let home = |name: &str| (name == "HOME").then(|| OsString::from("/Users/u"));
        assert_eq!(
            UserCache::root(&home, "lumos"),
            PathBuf::from("/Users/u/Library/Caches/lumos")
        );
    }
}
