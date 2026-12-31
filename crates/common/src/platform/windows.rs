//! Windows platform services. File identity and change time require a handle because `Metadata`
//! omits them.

use std::ffi::c_void;
use std::fs::{DirEntry, File, FileTimes, OpenOptions};
use std::mem::offset_of;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::{FileTimesExt as _, OpenOptionsExt};
use std::os::windows::io::AsRawHandle as _;
use std::path::{Component, Path, PathBuf, Prefix};
use std::{env, io};

use memmap2::Mmap;
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FLAG_WRITE_THROUGH, FILE_FLAGS_AND_ATTRIBUTES, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS,
    FILE_RENAME_INFO, FileBasicInfo, FileIdInfo, FileRenameInfoEx, GetDiskFreeSpaceExW,
    GetFileInformationByHandleEx, MOVE_FILE_FLAGS, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileInformationByHandle,
};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::JobObjects::{
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use crate::fs::PublicationMode;
use crate::platform::{FileId, Observed};

/// Join the console of the terminal that started this GUI binary, as Alacritty does, so `--help`,
/// logs and a panic's message reach it. A parent that handed a pipe, as an MCP client does, keeps
/// it. A launch from Explorer has no console to join, which the call's failure answers.
pub(super) fn attach_parent_console() {
    // SAFETY: `GetStdHandle` takes no pointer.
    let handed = |which| unsafe { GetStdHandle(which) }.is_ok();
    if handed(STD_OUTPUT_HANDLE) || handed(STD_ERROR_HANDLE) {
        return;
    }
    // SAFETY: `AttachConsole` takes no pointer.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.ok();
}

/// Open `url` through the shell, as Explorer does: no command line parses it, so `&`, `^` and `|`
/// in a query stay part of it, where `cmd /C start` reads them as its own
/// ([ShellExecuteW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shellexecutew)).
pub(super) fn open_url(url: &str, on_failure: impl FnOnce(io::Error) + Send + 'static) {
    // SAFETY: every argument is a live wide string or null, as `ShellExecuteW` takes them.
    let instance = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // Above 32 is success; at or below, the code is a shell `SE_ERR_*` no system error names.
    let code = instance.0 as usize;
    if code <= 32 {
        on_failure(io::Error::other(format!(
            "the shell did not open {url}: ShellExecuteW returned {code}"
        )));
    }
}

/// Refused for now: the access rules, which need a further feature of the `windows` crate.
pub(super) fn carry_metadata(from: &File, to: &File) -> io::Result<()> {
    let Ok(created) = from.metadata()?.created() else {
        return Ok(());
    };
    match to.set_times(FileTimes::new().set_created(created)) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        carried => carried,
    }
}

/// A new file at `path`, opened `FILE_FLAG_DELETE_ON_CLOSE` with every share mode, so the map can
/// open it beside the handle; the values are the Win32 headers'.
pub(super) fn create_deleted(path: &Path) -> io::Result<File> {
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x1 | 0x2 | 0x4;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .share_mode(FILE_SHARE_READ_WRITE_DELETE)
        .open(path)
}

/// Yes: Windows deletes the file when its last handle closes, and the map must not outlive it.
pub(super) const SCRATCH_MAP_NEEDS_HANDLE: bool = true;

pub(super) const fn advise_sequential(_map: &Mmap) {}

/// The bytes free to this user on the volume `path` lies on, disk quota counted.
pub(super) fn free_space(path: &Path) -> Option<u64> {
    let mut available = 0;
    // SAFETY: the path is a live wide string, and `available` is a local the call writes.
    unsafe { GetDiskFreeSpaceExW(&verbatim(path).ok()?, Some(&raw mut available), None, None) }
        .ok()?;
    Some(available)
}

/// `path` as the Win32 calls take it past 260 units: absolute, with the `\\?\` prefix that
/// `std::fs` gives its own calls ([maximum path
/// length](https://learn.microsoft.com/en-us/windows/win32/fileio/maximum-file-path-limitation)).
/// Refused: a `longPathAware` manifest, which also needs a registry value of the machine.
fn verbatim(path: &Path) -> io::Result<HSTRING> {
    let path = std::path::absolute(path)?;
    let (prefix, skipped) = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) => (r"\\?\", 0),
            // Its own leading `\\` gives way to the prefix.
            Prefix::UNC(..) => (r"\\?\UNC\", 2),
            _ => ("", 0),
        },
        _ => ("", 0),
    };
    let wide: Vec<u16> = prefix
        .encode_utf16()
        .chain(path.as_os_str().encode_wide().skip(skipped))
        .collect();
    Ok(HSTRING::from_wide(&wide))
}

/// The host's free memory, or what the commit limit still allows when that is less, or less where
/// the process's job object caps what a process or the whole job may commit, less what is
/// committed against the cap now. A cap alone would overstate what a process that already holds
/// memory can allocate.
pub(super) fn available_memory() -> u64 {
    let mut available = allocatable(&host_memory());
    let Some(limits) = job_limits() else {
        return available;
    };
    let flags = limits.BasicLimitInformation.LimitFlags;
    // Where the commit now cannot be read, the job's peak stands in: never less, and for a
    // process cap the peak of any process of the job.
    if flags.contains(JOB_OBJECT_LIMIT_PROCESS_MEMORY) {
        // SAFETY: `GetCurrentProcess` takes no argument and returns a pseudo-handle.
        let committed = committed_by(unsafe { GetCurrentProcess() })
            .unwrap_or(limits.PeakProcessMemoryUsed as u64);
        available = available.min((limits.ProcessMemoryLimit as u64).saturating_sub(committed));
    }
    if flags.contains(JOB_OBJECT_LIMIT_JOB_MEMORY) {
        // No query reports a job's commit now, only its peak; the processes' sum is it.
        let committed = job_committed().unwrap_or(limits.PeakJobMemoryUsed as u64);
        available = available.min((limits.JobMemoryLimit as u64).saturating_sub(committed));
    }
    available
}

/// The page file's figure is "the maximum amount of memory the current process can commit"
/// ([`MEMORYSTATUSEX`](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/ns-sysinfoapi-memorystatusex)),
/// past which an allocation fails however much RAM is free.
fn allocatable(host: &MEMORYSTATUSEX) -> u64 {
    host.ullAvailPhys.min(host.ullAvailPageFile)
}

/// The host's physical memory, or less where the process's job object caps what a process or the
/// whole job may commit.
pub(super) fn total_memory() -> u64 {
    let mut total = host_memory().ullTotalPhys;
    let Some(limits) = job_limits() else {
        return total;
    };
    let flags = limits.BasicLimitInformation.LimitFlags;
    if flags.contains(JOB_OBJECT_LIMIT_PROCESS_MEMORY) {
        total = total.min(limits.ProcessMemoryLimit as u64);
    }
    if flags.contains(JOB_OBJECT_LIMIT_JOB_MEMORY) {
        total = total.min(limits.JobMemoryLimit as u64);
    }
    total
}

fn host_memory() -> MEMORYSTATUSEX {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a local whose `dwLength` states its size, as the call needs.
    unsafe { GlobalMemoryStatusEx(&raw mut status) }
        .expect("GlobalMemoryStatusEx fills a status of the size it was given");
    status
}

pub(super) fn private_memory() -> u64 {
    // SAFETY: `GetCurrentProcess` takes no argument and returns a pseudo-handle.
    committed_by(unsafe { GetCurrentProcess() })
        .expect("GetProcessMemoryInfo reads the process that calls it")
}

/// The limits of the job this process runs in; `None` outside any job.
fn job_limits() -> Option<JOBOBJECT_EXTENDED_LIMIT_INFORMATION> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: `limits` is a local of the size the call is told, which it fills.
    unsafe {
        QueryInformationJobObject(
            None,
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            None,
        )
    }
    .ok()?;
    Some(limits)
}

fn committed_by(process: HANDLE) -> Option<u64> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `counters` is a local whose `cb` states its size, as the call needs.
    unsafe {
        GetProcessMemoryInfo(
            process,
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    }
    .ok()?;
    Some(counters.PrivateUsage as u64)
}

/// The memory every process of this job has committed; `None` when a process cannot be read.
fn job_committed() -> Option<u64> {
    // The list's header is two `u32`s, one `usize` here, and its ids follow; a list sized for one
    // id reports how many the job holds.
    // SAFETY: the call writes at most the byte size of `buffer`, which it is told.
    let query = |buffer: &mut Vec<usize>| unsafe {
        QueryInformationJobObject(
            None,
            JobObjectBasicProcessIdList,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * size_of::<usize>()) as u32,
            None,
        )
    };
    let mut buffer = vec![0usize; 2];
    query(&mut buffer).ok();
    let header = buffer.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
    // SAFETY: `buffer` is initialized and at least the list's header in size, and `usize` aligns
    // it.
    let assigned = unsafe { (*header).NumberOfAssignedProcesses } as usize;
    buffer = vec![0usize; 1 + assigned.max(1)];
    query(&mut buffer).ok()?;
    let header = buffer.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
    // SAFETY: `buffer` is initialized and at least the list's header in size, and `usize` aligns
    // it.
    let listed = unsafe { (*header).NumberOfProcessIdsInList } as usize;
    buffer[1..=listed.min(buffer.len() - 1)]
        .iter()
        .map(|&id| {
            let process =
                // SAFETY: `OpenProcess` takes no pointer; a failure is handled.
                unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id as u32) }.ok()?;
            let committed = committed_by(process);
            // SAFETY: `process` is a handle this function opened and closes once.
            unsafe { CloseHandle(process) }.ok();
            committed
        })
        .sum()
}

pub(super) fn user_cache_root(var: &dyn Fn(&str) -> Option<PathBuf>) -> PathBuf {
    var("LOCALAPPDATA").unwrap_or_else(env::temp_dir)
}

/// Windows lists no memory-backed file system, and a RAM disk is a volume like any other.
pub(super) const fn memory_backed(_path: &Path) -> Option<String> {
    None
}

/// 100 ns ticks from 1601-01-01, the Windows file-time epoch, to the Unix epoch.
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// A file link; Windows tells a link to a file from one to a directory when it makes it.
pub(super) fn symlink(original: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(original, link)
}

pub(super) fn symlink_dir(original: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(original, link)
}

/// `MoveFileExW`, then, where it refuses because a handle holds the destination open, the rename
/// with POSIX semantics, which replaces a file that still has handles open. `std::fs::rename`
/// takes the two in this order: every file system takes `MoveFileExW`, only some the second.
pub(super) fn replace(source: &Path, destination: &Path, mode: PublicationMode) -> io::Result<()> {
    let destination = verbatim(destination)?;
    let source_name = verbatim(source)?;
    let mut flags = MOVEFILE_REPLACE_EXISTING;
    if mode == PublicationMode::Durable {
        flags |= MOVEFILE_WRITE_THROUGH;
    }
    // SAFETY: both paths are live wide strings.
    let Err(error) = (unsafe { MoveFileExW(&source_name, &destination, flags) }) else {
        return Ok(());
    };
    if WIN32_ERROR::from_error(&error) != Some(ERROR_ACCESS_DENIED) {
        return Err(error.into());
    }
    rename_posix(source, &destination, mode).map_err(|_| error.into())
}

/// `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`, which fails where anything stands at the
/// destination ([MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)).
/// `std::fs::rename` passes the flag, and a folder then takes a file's place.
pub(super) fn rename_dir(source: &Path, destination: &Path) -> io::Result<()> {
    let (source, destination) = (verbatim(source)?, verbatim(destination)?);
    // SAFETY: both paths are live wide strings.
    unsafe { MoveFileExW(&source, &destination, MOVE_FILE_FLAGS(0)) }.map_err(io::Error::from)
}

/// `source` renamed to `destination` through `FileRenameInfoEx`; the flags' values are the Win32
/// headers'. `MOVEFILE_WRITE_THROUGH` opens its source handle write-through and renames through
/// it, as ReactOS's `MoveFileWithProgressW` shows, so a durable rename does the same.
fn rename_posix(source: &Path, destination: &HSTRING, mode: PublicationMode) -> io::Result<()> {
    const FILE_RENAME_FLAG_REPLACE_IF_EXISTS: u32 = 0x1;
    const FILE_RENAME_FLAG_POSIX_SEMANTICS: u32 = 0x2;
    let mut options = OpenOptions::new();
    options.access_mode(DELETE.0);
    if mode == PublicationMode::Durable {
        options.custom_flags(FILE_FLAG_WRITE_THROUGH.0);
    }
    let file = options.open(source)?;

    // The name follows the struct in one buffer, and the buffer's zeros end it; a `u64` buffer
    // holds the struct's alignment.
    let name_len = size_of_val::<[u16]>(destination);
    let size = offset_of!(FILE_RENAME_INFO, FileName) + name_len + size_of::<u16>();
    let mut buffer = vec![0u64; size.div_ceil(size_of::<u64>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buffer` is aligned for and as large as the header and the name that follows it.
    unsafe {
        (*info).Anonymous.Flags =
            FILE_RENAME_FLAG_REPLACE_IF_EXISTS | FILE_RENAME_FLAG_POSIX_SEMANTICS;
        (*info).FileNameLength = u32::try_from(name_len).expect("a path's length fits u32");
        (&raw mut (*info).FileName)
            .cast::<u16>()
            .copy_from_nonoverlapping(destination.as_ptr(), destination.len());
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfoEx,
            info.cast::<c_void>(),
            u32::try_from(size).expect("a path's length fits u32"),
        )
    }
    .map_err(io::Error::from)
}

pub(super) fn sync(file: &File) -> io::Result<()> {
    file.sync_all()
}

/// Nothing: a durable rename goes through a write-through handle, which returns once on disk.
#[expect(
    clippy::unnecessary_wraps,
    reason = "one signature on every system: Unix syncs the directory, which can fail"
)]
pub(super) const fn sync_parent(_parent: &Path) -> io::Result<()> {
    Ok(())
}

pub(super) fn observe(path: &Path) -> io::Result<Observed> {
    observe_opened(path, FILE_FLAG_BACKUP_SEMANTICS)
}

pub(super) fn observe_entry(entry: &DirEntry) -> io::Result<Observed> {
    observe_opened(
        &entry.path(),
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )
}

/// `Metadata` holds neither the file id nor the change time, so the open file is asked for both. It
/// is opened for its attributes alone, so a file another process holds open for writing still
/// answers, and `FILE_FLAG_BACKUP_SEMANTICS` lets it be a folder.
fn observe_opened(path: &Path, flags: FILE_FLAGS_AND_ATTRIBUTES) -> io::Result<Observed> {
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(flags.0)
        .open(path)?;
    Ok(Observed {
        metadata: file.metadata()?,
        file_id: query::<FILE_ID_INFO>(&file, FileIdInfo).map(|info| FileId {
            volume: info.VolumeSerialNumber,
            file: u128::from_le_bytes(info.FileId.Identifier),
        }),
        changed_ns: query::<FILE_BASIC_INFO>(&file, FileBasicInfo)
            .map(|info| i128::from(info.ChangeTime - UNIX_EPOCH_TICKS) * 100),
    })
}

fn query<T: Default>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> Option<T> {
    let mut info = T::default();
    // SAFETY: `info` is a local of the size the call is told, which it fills.
    let answered = unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            class,
            (&raw mut info).cast::<c_void>(),
            u32::try_from(size_of::<T>()).expect("a file information struct's size fits u32"),
        )
    };
    answered.is_ok().then_some(info)
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::env;
    use std::ffi::{OsString, c_void};
    use std::fs::{self, File, Permissions};
    use std::os::windows::ffi::OsStringExt as _;
    use std::path::{Path, PathBuf};

    use memmap2::Mmap;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_NO_MORE_FILES, ERROR_PRIVILEGE_NOT_HELD, HANDLE, HLOCAL, LocalFree,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };

    use crate::platform::windows::symlink;

    pub(crate) fn thread_names() -> Vec<String> {
        // SAFETY: the snapshot's handle is closed below, and `entry` states its size.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }
            .expect("the system lists its threads");
        let mut entry = THREADENTRY32 {
            dwSize: u32::try_from(size_of::<THREADENTRY32>()).expect("an entry is short"),
            ..Default::default()
        };
        let mut names = Vec::new();
        // SAFETY: `entry` is a local whose `dwSize` states its size, and `snapshot` is live.
        let mut listed = unsafe { Thread32First(snapshot, &raw mut entry) };
        while listed.is_ok() {
            // SAFETY: `GetCurrentProcessId` takes no argument.
            if entry.th32OwnerProcessID == unsafe { GetCurrentProcessId() } {
                names.extend(thread_name(entry.th32ThreadID));
            }
            // SAFETY: `entry` is a local whose `dwSize` states its size, and `snapshot` is live.
            listed = unsafe { Thread32Next(snapshot, &raw mut entry) };
        }
        assert_eq!(listed, Err(ERROR_NO_MORE_FILES.into()));
        // SAFETY: `snapshot` is a handle this function opened and closes once.
        unsafe { CloseHandle(snapshot) }.expect("close the snapshot");
        names
    }

    fn thread_name(id: u32) -> Option<String> {
        let thread: HANDLE =
            // SAFETY: `OpenThread` takes no pointer; a failure is handled.
            unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) }.ok()?;
        // SAFETY: `thread` is a live handle.
        let name = unsafe { GetThreadDescription(thread) }.map(|text| {
            // SAFETY: the system hands a string that ends in a nul, to free with `LocalFree`.
            unsafe {
                let name = String::from_utf16_lossy(text.as_wide());
                LocalFree(Some(HLOCAL(text.0.cast::<c_void>())));
                name
            }
        });
        // SAFETY: `thread` is a handle this function opened and closes once.
        unsafe { CloseHandle(thread) }.expect("close the thread's handle");
        name.ok()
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

    pub(crate) const SCRATCH_KEEPS_NAME: bool = true;

    /// `None`: Windows has no mode bits. An unreadable path takes an ACL that denies the user,
    /// yet an open that asks for no access still reads its attributes, as `CreateFileW`'s docs
    /// state, so a Unix fixture's other effects would not follow.
    pub(crate) const fn take_permissions(_path: &Path) -> Option<Permissions> {
        None
    }

    pub(crate) const fn make_socket(_path: &Path) -> bool {
        false
    }

    /// Whether a link made in `dir` succeeds: Windows refuses one outside Developer Mode or an
    /// elevated process. A link to a missing file, removed at once, tells.
    pub(crate) fn symlinks_allowed(dir: &Path) -> bool {
        let link = dir.join("symlink-probe");
        let refused =
            i32::try_from(ERROR_PRIVILEGE_NOT_HELD.0).expect("a Win32 error code is 16 bits");
        match symlink(&dir.join("symlink-probe-target"), &link) {
            Ok(()) => {
                fs::remove_file(&link).expect("remove the symlink probe");
                true
            }
            Err(error) if error.raw_os_error() == Some(refused) => false,
            Err(error) => panic!("make a symlink probe in {}: {error}", dir.display()),
        }
    }

    /// One unpaired UTF-16 surrogate, `0xDC00 + idx`.
    pub(crate) fn non_unicode_name(idx: u8) -> OsString {
        OsString::from_wide(&[0xDC00 + u16::from(idx)])
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::ffi::CStr;
    use std::fs::{FileTimes, OpenOptions, Permissions};
    use std::os::windows::fs::FileTimesExt as _;
    use std::path::Path;
    use std::time::SystemTime;

    pub(crate) fn set_created(path: &Path, time: SystemTime) -> bool {
        OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(FileTimes::new().set_created(time))
            .unwrap();
        true
    }

    pub(crate) const fn set_attribute(_path: &Path, _name: &CStr, _value: &[u8]) -> bool {
        false
    }

    pub(crate) fn attribute(_path: &Path, _name: &CStr) -> Vec<u8> {
        unreachable!("no attribute was set")
    }

    /// `None`: `Permissions` is the read-only flag alone here, and a publication refuses a
    /// read-only destination.
    pub(crate) const fn set_uncommon_permissions(_path: &Path) -> Option<Permissions> {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use windows::Win32::System::SystemInformation::MEMORYSTATUSEX;

    use crate::fs::{PublicationMode, publish_bytes};
    use crate::platform::windows::{allocatable, verbatim};
    use crate::{FileSystem, TempDir};

    #[test]
    fn a_path_takes_the_prefix_of_its_kind() {
        for (path, expected) in [
            (r"C:\a\b", r"\\?\C:\a\b"),
            ("C:/a/b", r"\\?\C:\a\b"),
            (r"\\srv\share\f", r"\\?\UNC\srv\share\f"),
            (r"\\?\C:\a", r"\\?\C:\a"),
        ] {
            let wide = verbatim(Path::new(path)).unwrap();
            assert_eq!(wide.to_string_lossy(), expected, "{path}");
        }
    }

    /// Four folders of 80 letters put the file past 320 units, whatever the temporary folder.
    #[test]
    fn a_long_path_publishes_and_states_its_free_space() {
        let dir = TempDir::new("common-long-path");
        let mut folder = dir.path().to_path_buf();
        for _ in 0..4 {
            folder.push("d".repeat(80));
        }
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("state.bin");
        for (mode, text) in [
            (PublicationMode::Durable, "durable"),
            (PublicationMode::Cache, "cache"),
        ] {
            publish_bytes(&path, text.as_bytes(), mode).unwrap();
            assert_eq!(fs::read(&path).unwrap(), text.as_bytes());
        }
        assert!(FileSystem::free_space(&folder).is_some_and(|bytes| bytes > 0));
    }

    #[test]
    fn free_memory_past_the_commit_limit_is_not_allocatable() {
        const GIB: u64 = 1 << 30;
        for (free, commit) in [(18, 6), (6, 18)] {
            let host = MEMORYSTATUSEX {
                ullAvailPhys: free * GIB,
                ullAvailPageFile: commit * GIB,
                ..Default::default()
            };
            assert_eq!(allocatable(&host), 6 * GIB);
        }
    }
}
