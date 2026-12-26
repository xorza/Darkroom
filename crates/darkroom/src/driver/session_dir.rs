//! The folder a live session keeps its copies and shots in, and the sweep of what ended sessions
//! left. `crates/darkroom/AGENTS.md`, "The editor harness", "A session's folder is
//! swept by a later start, by its lock".

use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::{ErrorChain, FileLock, TempDir, env, fs, temp_dir_tag};

const TAG: &str = "driver";
const LOCK: &str = "lock";
/// A younger folder may be one whose session has not locked it yet.
const SETTLED_AGE: Duration = Duration::from_mins(1);

/// A live session's own folder in the system's temporary directory.
#[derive(Debug)]
pub(crate) struct SessionDir {
    /// Declared first, so it is removed while the lock is still held.
    dir: TempDir,
    #[expect(dead_code, reason = "held for as long as the folder is in use")]
    lock: FileLock,
}

impl SessionDir {
    pub(crate) fn create_in(temp: &Path) -> io::Result<Self> {
        let dir = TempDir::create_in(temp, TAG)?;
        // Only a sweep takes another session's lock, and none of a folder this young.
        let lock = FileLock::try_lock(dir.join(LOCK))?.ok_or(io::ErrorKind::ResourceBusy)?;
        Ok(Self { dir, lock })
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Remove what sessions that did not end by themselves left in the temporary directory.
pub fn sweep_left() {
    sweep_in(&env::temp_dir(), SystemTime::now());
}

fn sweep_in(temp: &Path, now: SystemTime) {
    let entries = match fs::read_dir(temp) {
        Ok(entries) => entries,
        Err(error) => return passed_over(temp, &error),
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str().and_then(temp_dir_tag) != Some(TAG) {
            continue;
        }
        let folder = entry.path();
        if let Err(error) = fs::entry_metadata(&entry).and_then(|metadata| {
            // One of the future is as young as one can be.
            let settled = now
                .duration_since(metadata.modified()?)
                .is_ok_and(|age| age > SETTLED_AGE);
            if metadata.is_dir() && settled {
                remove_unheld(&folder)?;
            }
            Ok(())
        }) {
            passed_over(&folder, &error);
        }
    }
}

/// Remove `folder` unless its session lives. A missing lock file reads as free, which a removal that
/// was cut off can leave.
fn remove_unheld(folder: &Path) -> io::Result<()> {
    let Some(_held) = FileLock::try_lock(folder.join(LOCK))? else {
        return Ok(());
    };
    fs::remove_dir_all(folder)
}

/// Another user's, or one that another sweep removes meanwhile.
fn passed_over(path: &Path, error: &io::Error) {
    tracing::debug!(
        "darkroom: the sweep of left session folders passed over {}: {}",
        path.display(),
        ErrorChain::new(error)
    );
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use common::{TempDir, fs};

    use crate::driver::session_dir::{SessionDir, sweep_in};

    /// A folder over a minute old whose lock is free goes with what it holds, one with no lock file
    /// too; a younger one stays, and so do a live session's, another tag's and a file.
    #[test]
    fn a_sweep_removes_the_folders_no_session_holds() {
        let temp = TempDir::new("darkroom-session-sweep");
        let live = SessionDir::create_in(temp.path()).unwrap();
        let live_path = live.path().to_path_buf();
        let [crashed, unlocked, other, file] = [
            "darkroom-driver-1-0",
            "darkroom-driver-1-1",
            "darkroom-other-1-0",
            "darkroom-driver-1-2",
        ]
        .map(|name| temp.join(name));
        fs::create_dir_all(crashed.join("shots")).unwrap();
        fs::write(crashed.join("shots").join("a.png"), b"shot").unwrap();
        fs::write(crashed.join("lock"), b"").unwrap();
        fs::create_dir(&unlocked).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(&file, b"").unwrap();
        let newest = temp
            .entries()
            .iter()
            .map(|path| fs::metadata(path).unwrap().modified().unwrap())
            .max()
            .unwrap();

        sweep_in(temp.path(), newest + Duration::from_secs(59));
        assert_eq!(temp.entry_count(), 5);
        sweep_in(temp.path(), newest + Duration::from_secs(61));
        let mut kept = [live_path.clone(), other, file];
        kept.sort();
        assert_eq!(temp.entries(), kept);
        drop(live);
        assert!(!fs::exists(&live_path));
    }
}
