//! [`FileLock`]: one holder of a file at a time, across processes.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// How long [`FileLock::lock_within`] sleeps between two looks, as no system waits for a file lock
/// with a limit.
const POLL: Duration = Duration::from_millis(5);

/// An exclusive hold on a file, made when it is not there. It ends as this drops, or as the
/// process ends in any way, so a lock found free means its holder is gone.
#[derive(Debug)]
pub struct FileLock {
    #[expect(dead_code, reason = "held open, which holds the lock")]
    file: File,
}

impl FileLock {
    /// `None` while another holder has `path`.
    pub fn try_lock(path: impl AsRef<Path>) -> io::Result<Option<Self>> {
        Self::lock_within(path, Duration::ZERO)
    }

    /// Wait at most `limit` until no one else holds `path`; `None` where someone still does.
    pub fn lock_within(path: impl AsRef<Path>, limit: Duration) -> io::Result<Option<Self>> {
        let file = open(path.as_ref())?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(Self { file })),
                Err(TryLockError::Error(error)) => return Err(error),
                Err(TryLockError::WouldBlock) => {}
            }
            let left = limit.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Ok(None);
            }
            thread::sleep(POLL.min(left));
        }
    }
}

fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(test)]
mod tests {
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use crate::fs::file_lock::FileLock;
    use crate::fs::temp_dir::TempDir;
    use crate::thread;

    #[test]
    fn a_file_has_one_holder_until_it_drops() {
        let dir = TempDir::new("common-file-lock");
        let path = dir.join("a.lock");
        let held = FileLock::try_lock(&path).unwrap().expect("no one held it");
        assert!(FileLock::try_lock(&path).unwrap().is_none());
        assert!(FileLock::try_lock(dir.join("b.lock")).unwrap().is_some());
        drop(held);
        let held = FileLock::try_lock(&path).unwrap().unwrap();
        assert!(FileLock::try_lock(&path).unwrap().is_none());
        drop(held);
        assert!(FileLock::try_lock(&path).unwrap().is_some());
    }

    /// A held file ends the wait at its limit, and one let go meanwhile is taken before it.
    #[test]
    fn a_wait_for_a_held_file_ends_at_its_limit() {
        let dir = TempDir::new("common-file-lock-wait");
        let path = dir.join("a.lock");
        let held = FileLock::try_lock(&path).unwrap().unwrap();
        let limit = Duration::from_millis(20);
        let start = Instant::now();
        assert!(FileLock::lock_within(&path, limit).unwrap().is_none());
        assert!(start.elapsed() >= limit);

        // The clock starts before the holder's sleep, so the wait spans it whole.
        let far = Duration::from_secs(10);
        let start = Instant::now();
        let holder = thread::spawn("lock-hold", move || {
            sleep(limit);
            drop(held);
        });
        assert!(FileLock::lock_within(&path, far).unwrap().is_some());
        let waited = start.elapsed();
        assert!(waited >= limit, "{waited:?}");
        assert!(waited < far, "{waited:?}");
        holder.join().unwrap();
    }
}
