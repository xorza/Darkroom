//! [`FileIdentity`]: what a cache keyed on a file compares to tell whether the file changed.

use std::fs::DirEntry;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::platform;
use crate::platform::Observed;

/// Cache key from file length, modification time and, where the system states it, change time.
///
/// Tools such as `cp -p` can preserve length and modification time; the change time moves with each
/// write and rename whatever they restore. A change of metadata alone can trigger a harmless
/// rebuild. Same-length edits within one filesystem tick (2 s on FAT) can still go undetected.
/// Refused: the file's id on its system, whose device number a remount gives anew, so every key
/// kept over one would move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileIdentity {
    pub len: u64,
    /// Nanoseconds from the Unix epoch, **negative before it**. Signed because an unsigned offset
    /// gives every pre-1970 time the same `0` as the epoch itself.
    pub mtime_ns: i128,
    /// When the file or its metadata last changed — `st_ctime` on Unix, the change time on
    /// Windows — in nanoseconds from the Unix epoch; `None` where it is not stated.
    pub changed_ns: Option<i128>,
}

impl FileIdentity {
    /// The identity of the file `path` names, following a link. Fails where the system states no
    /// modification time.
    pub fn of(path: &Path) -> io::Result<Self> {
        Self::observed(&platform::observe(path)?)
    }

    /// The identity of `entry` itself: a link is not followed.
    pub fn of_entry(entry: &DirEntry) -> io::Result<Self> {
        Self::observed(&platform::observe_entry(entry)?)
    }

    fn observed(observed: &Observed) -> io::Result<Self> {
        Ok(Self {
            len: observed.metadata.len(),
            mtime_ns: epoch_offset_ns(observed.metadata.modified()?),
            changed_ns: observed.changed_ns,
        })
    }

    /// Every field in a fixed little-endian layout, an unstated change time a `0` byte and a stated
    /// one a `1` before its value: what a digest keyed on the identity folds.
    pub fn write_to(&self, mut write: impl FnMut(&[u8])) {
        write(&self.len.to_le_bytes());
        write(&self.mtime_ns.to_le_bytes());
        match self.changed_ns {
            Some(changed) => {
                write(&[1]);
                write(&changed.to_le_bytes());
            }
            None => write(&[0]),
        }
    }
}

/// Nanoseconds from the Unix epoch to `time`, negative before it, so pre-epoch times stay distinct.
pub fn epoch_offset_ns(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i128::try_from(after.as_nanos()).expect("a time offset in ns fits i128"),
        Err(before) => {
            -i128::try_from(before.duration().as_nanos()).expect("a time offset in ns fits i128")
        }
    }
}

#[cfg(test)]
mod tests;
