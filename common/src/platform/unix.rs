//! What Linux and macOS share: a scratch file unlinked while open, read-ahead advice, a rename
//! that replaces in one step, a directory synced for its renames to last, metadata that states the
//! device, the inode and the change time, and a program left running that leaves no zombie.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

use memmap2::{Advice, Mmap};

use crate::fs::PublicationMode;
use crate::fs::file_identity::FileId;
use crate::platform::{Observed, Stated};
use crate::thread;

/// Start `program` with `args` and leave it running: nothing reads its output, and a thread of
/// its own waits for its exit, so the system reaps it rather than keep a zombie. `on_failure`
/// hears a start that fails, here, or a nonzero exit, on that thread.
pub(super) fn spawn_detached(
    program: &str,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    on_failure: impl FnOnce(io::Error) + Send + 'static,
) {
    let mut child = match Command::new(program).args(args).spawn() {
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

pub(super) fn sync_parent(parent: &Path) -> io::Result<()> {
    File::open(parent)?.sync_all()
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

    /// One byte, `0x80 + idx`, which no UTF-8 sequence holds alone.
    pub(crate) fn non_unicode_name(idx: u8) -> OsString {
        OsString::from_vec(vec![0x80 + idx])
    }

    #[cfg(test)]
    pub(crate) const METADATA_HOLDS_STATED: bool = true;

    /// Mode `0o640`, which a new file does not take under the usual umask.
    #[cfg(test)]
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
    use std::io;
    use std::sync::mpsc;
    use std::time::Duration;

    use crate::platform::unix::spawn_detached;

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
}
