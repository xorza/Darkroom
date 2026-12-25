//! What Linux and macOS share: a scratch file unlinked while open, read-ahead advice, a rename
//! that replaces in one step, a directory synced for its renames to last, metadata that states the
//! device, the inode and the change time, and a program left running that leaves no zombie.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};

use memmap2::{Advice, Mmap};

use crate::fs::PublicationMode;
use crate::fs::file_identity::FileId;
use crate::platform::{self, Observed, Stated};
use crate::thread;

/// Start `program` with `args` and leave it running: its streams are null, as this process's
/// stdout may be a protocol, and a thread of its own waits for its exit, so the system reaps it rather than keep a zombie. `on_failure`
/// hears a start that fails, here, or a nonzero exit, on that thread.
pub(super) fn spawn_detached(
    program: &str,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    on_failure: impl FnOnce(io::Error) + Send + 'static,
) {
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return on_failure(error),
    };
    let program = program.to_owned();
    thread::spawn("child-reaper", move || match child.wait() {
        Ok(status) if status.success() => {}
        Ok(status) => on_failure(io::Error::other(format!("{program} ended with {status}"))),
        Err(error) => on_failure(error),
    });
}

/// A new file at `path`, unlinked as soon as it is created. A crash in between can leave it
/// behind, empty.
pub(super) fn create_deleted(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)?;
    fs::remove_file(path)?;
    Ok(file)
}

pub(super) const SCRATCH_MAP_NEEDS_HANDLE: bool = false;

/// A hint that the map is read front to back; a refusal reads the same bytes, so it is no error.
pub(super) fn advise_sequential(map: &Mmap) {
    map.advise(Advice::Sequential).ok();
}

pub(super) fn symlink(original: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(original, link)
}

pub(super) fn symlink_dir(original: &Path, link: &Path) -> io::Result<()> {
    symlink(original, link)
}

pub(super) fn replace(source: &Path, destination: &Path, _mode: PublicationMode) -> io::Result<()> {
    fs::rename(source, destination)
}

/// Passed over, as PostgreSQL's `fsync_fname` does
/// ([source](https://github.com/postgres/postgres/blob/master/src/common/file_utils.c)): a folder
/// this process may write and not read, and a file system that syncs no folder.
pub(super) fn sync_parent(parent: &Path) -> io::Result<()> {
    let folder = match File::open(parent) {
        Err(error) if error.raw_os_error() == Some(libc::EACCES) => return Ok(()),
        opened => opened?,
    };
    match platform::sync(&folder) {
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::EINVAL | libc::EBADF | libc::ENOTSUP)
            ) =>
        {
            Ok(())
        }
        synced => synced,
    }
}

pub(super) fn stated(metadata: &Metadata) -> Stated {
    Stated {
        file_id: Some(FileId {
            volume: metadata.dev(),
            file: u128::from(metadata.ino()),
        }),
        changed_ns: Some(
            i128::from(metadata.ctime()) * 1_000_000_000 + i128::from(metadata.ctime_nsec()),
        ),
    }
}

pub(super) fn observe(path: &Path) -> io::Result<Observed> {
    let metadata = fs::metadata(path)?;
    let stated = stated(&metadata);
    Ok(Observed { metadata, stated })
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::ffi::OsString;
    use std::fs::{self, Permissions};
    use std::os::unix::ffi::OsStringExt as _;
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixListener;
    use std::path::Path;

    pub(crate) const SCRATCH_KEEPS_NAME: bool = false;

    #[expect(
        clippy::unnecessary_wraps,
        reason = "one signature on every system: Windows has no mode to take away"
    )]
    pub(crate) fn take_permissions(path: &Path) -> Option<Permissions> {
        let original = fs::metadata(path)
            .expect("an unreadable fixture starts from an existing path")
            .permissions();
        fs::set_permissions(path, Permissions::from_mode(0o000))
            .expect("take a fixture's permissions away");
        Some(original)
    }

    pub(crate) const fn symlinks_allowed(_dir: &Path) -> bool {
        true
    }

    pub(crate) fn make_socket(path: &Path) -> bool {
        // The socket stays in the folder once its listener is closed.
        UnixListener::bind(path).expect("bind a fixture's socket");
        true
    }

    /// One byte, `0x80 + idx`, which no UTF-8 sequence holds alone.
    pub(crate) fn non_unicode_name(idx: u8) -> OsString {
        OsString::from_vec(vec![0x80 + idx])
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;

    pub(crate) const METADATA_HOLDS_STATED: bool = true;

    /// Mode `0o640`, which a new file does not take under the usual umask.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "one signature on every system: Windows has no such permissions"
    )]
    pub(crate) fn set_uncommon_permissions(path: &Path) -> Option<Permissions> {
        fs::set_permissions(path, Permissions::from_mode(0o640)).unwrap();
        Some(fs::metadata(path).unwrap().permissions())
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::mpsc;
    use std::time::Duration;
    use std::{env, io, thread};

    use crate::fs::{PublicationMode, publish_bytes};
    use crate::platform::unix::spawn_detached;
    use crate::{TempDir, process};

    /// What `on_failure` of a run of `program` hears; `None` if the reaper thread ends silent.
    fn failure_of(program: &str, args: &[&str]) -> Option<String> {
        let (send, receive) = mpsc::channel::<io::Error>();
        spawn_detached(program, args, move |error| send.send(error).unwrap());
        // Disconnected once the reaper drops `on_failure` unheard. The bound is for a hang alone.
        match receive.recv_timeout(Duration::from_secs(10)) {
            Ok(error) => Some(error.to_string()),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("{program} never ended"),
        }
    }

    /// A program that succeeds says nothing, a nonzero exit says so with the program and its
    /// code, and one that does not start says so at once.
    #[test]
    fn a_failure_reaches_the_callback() {
        assert_eq!(failure_of("sh", &["-c", "exit 0"]), None);
        assert_eq!(
            failure_of("sh", &["-c", "exit 3"]).as_deref(),
            Some("sh ended with exit status: 3")
        );
        assert!(failure_of("darkroom-no-such-program", &[]).is_some());
    }

    /// A child of this test starts a program that writes both its streams, and neither line
    /// reaches the child's own.
    #[test]
    fn a_program_left_running_writes_nothing_here() {
        const CHILD: &str = "DARKROOM_TEST_DETACHED";
        if env::var_os(CHILD).is_some() {
            assert_eq!(
                failure_of("sh", &["-c", "echo leaked; echo leaked >&2"]),
                None
            );
            return;
        }
        let name = thread::current().name().unwrap().to_owned();
        let output = process::output(
            env::current_exe().unwrap(),
            ["--exact", &name, "--nocapture"],
            [(CHILD, "1")],
        )
        .unwrap();
        assert!(output.status.success(), "{output:?}");
        for stream in [output.stdout, output.stderr] {
            let text = String::from_utf8(stream).unwrap();
            assert!(!text.contains("leaked"), "{text}");
        }
    }

    /// A folder with mode `0o300` takes a new file and no open, so nothing can sync it.
    #[test]
    fn a_folder_that_cannot_be_opened_still_takes_a_durable_file() {
        let dir = TempDir::new("common-publication-unsynced");
        let folder = dir.join("write-only");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("state.bin");
        fs::set_permissions(&folder, Permissions::from_mode(0o300)).unwrap();
        let published = publish_bytes(&path, b"new", PublicationMode::Durable);
        fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();
        published.unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }
}
