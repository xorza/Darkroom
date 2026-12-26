//! [`Recovery`]: a copy of the unsaved work, for the launch after a crash.
//!
//! - **One copy a session, beside the preferences, offered at the next start.** The project file
//!   changes at a save alone. [Blender](https://docs.blender.org/manual/en/4.2/troubleshooting/recover.html)
//!   and [Krita](https://docs.krita.org/en/user_manual/autosave.html) keep one too. Refused: saving
//!   the project as it is edited, which takes the meaning from Save.
//! - **A copy belongs to whoever holds its lock**, which the system frees however a process ends:
//!   a copy whose lock is free is a crashed session's, and two launches at once never offer the
//!   same one. Refused: a process id in the name, which another process takes later.
//! - **A crash costs at most [`INTERVAL`] of editing**: an edit is written at once, or that long
//!   after the last write, the document cloned on the frame, and encoded and written on a thread of
//!   its own. Blender writes every two minutes; a graph is small. A hidden window draws no frame, so
//!   what the last interval before it hid still waits is written once it shows.
//! - **What does not read costs only itself**: a launch offers the other copies, takes one of its
//!   own, and says once how many it left. Refused: a dialog for such a copy, in which a person can
//!   do nothing.

mod recovery_copy;

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::io;
use std::mem;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use common::fs::PublicationMode;
use common::{ErrorChain, FileLock, Id, fs, thread};
use scenarium::Library;
use thiserror::Error;

use crate::core::document::Document;
use crate::core::document::read_document::ReadDocument;
use crate::core::io::document;
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::open_document::{OpenDocument, RecoveryFile};
use crate::core::recovery::recovery_copy::RecoveryCopy;

/// The least time between two writes, and so the longest an edit waits.
const INTERVAL: Duration = Duration::from_secs(30);

/// How long after a write starts the frame looks for its end.
const WRITE_POLL: Duration = Duration::from_secs(1);

/// The most crashed sessions whose copies are kept; past it the oldest go.
const LEFT_COUNT_MAX: usize = 10;

/// How long a launch waits for another to claim, which takes far less; past it that one is stuck.
const CLAIM_WAIT_MAX: Duration = Duration::from_secs(2);

/// Held while a launch claims the copies in the folder and its own, so that none takes a file
/// another is still making.
const FOLDER_LOCK: &str = "folder.lock";

/// This session's recovery copy.
#[derive(Debug)]
pub(crate) struct Recovery {
    copy: RecoveryCopy,
    /// Whether a write started since the copy was last removed, so its file may be there.
    stands: bool,
    /// The content revision of the last write; `None` when there is none, or it failed.
    written: Option<u64>,
    /// When the last write started, whatever became of it.
    wrote_at: Option<Duration>,
    /// At most one write in flight.
    writing: Option<JoinHandle<Result<(), DocumentSaveError>>>,
    /// How the last write ended, until a tick hands it on.
    landed: Option<Result<(), DocumentSaveError>>,
    /// Whether the last write a tick handed on had failed.
    failed: bool,
    /// The copy this session restored, removed once its own holds that work.
    restored: Option<RecoveryCopy>,
}

/// A crashed session's unsaved work.
#[derive(Debug)]
pub(crate) struct LeftBehind {
    copy: RecoveryCopy,
    /// Boxed, as a dialog holds one beside dialogs of a few words.
    contents: Box<RecoveryFile<ReadDocument>>,
}

/// What [`Recovery::open`] found and claimed.
#[derive(Debug)]
pub(crate) struct OpenedRecovery {
    pub(crate) recovery: Recovery,
    /// The newest first.
    pub(crate) left: Vec<LeftBehind>,
    /// Those that stay in the folder and are not offered.
    pub(crate) unread: Vec<UnreadCopy>,
}

/// A crashed session's copy that a launch could not offer.
#[derive(Debug, Error)]
#[error("the recovery copy {path} was not read", path = .path.display())]
pub(crate) struct UnreadCopy {
    /// The recovery folder's, for one that did not list.
    path: PathBuf,
    #[source]
    error: UnreadCopyError,
}

#[derive(Debug, Error)]
pub(crate) enum UnreadCopyError {
    #[error("it could not be claimed")]
    Claim(#[source] io::Error),
    #[error(transparent)]
    Load(#[from] DocumentLoadError),
}

/// What a tick leaves its caller to do.
#[derive(Debug, Default)]
pub(crate) struct RecoveryTick {
    /// How long until there is more to do; `None` until the document changes.
    pub(crate) due: Option<Duration>,
    /// A write that failed since the last tick, or `Ok` once that is over: a later one landed, or
    /// nothing is unsaved.
    pub(crate) landed: Option<Result<(), DocumentSaveError>>,
}

impl Recovery {
    /// Claim a new copy in `folder`, made when it is not there, and each a crashed session left.
    /// The error is of the new one alone.
    pub(crate) fn open(folder: &Path) -> io::Result<OpenedRecovery> {
        Self::open_within(folder, CLAIM_WAIT_MAX)
    }

    /// [`Self::open`], offering what crashed sessions left only where the folder's lock comes free
    /// `within` this time.
    fn open_within(folder: &Path, within: Duration) -> io::Result<OpenedRecovery> {
        fs::create_dir_all(folder)?;
        let claiming = FileLock::lock_within(folder.join(FOLDER_LOCK), within);
        let mut left = Vec::new();
        let mut unread = Vec::new();
        match &claiming {
            Ok(Some(_)) => {
                for copy in claim_left(folder, &mut unread) {
                    match copy.load() {
                        Ok(contents) => left.push(LeftBehind {
                            copy,
                            contents: Box::new(contents),
                        }),
                        Err(error) => unread.push(UnreadCopy {
                            path: copy.file,
                            error: error.into(),
                        }),
                    }
                }
            }
            Ok(None) => tracing::warn!(
                target: "darkroom::recovery",
                "another launch holds the recovery folder, so no copy in it is offered"
            ),
            Err(error) => tracing::warn!(
                target: "darkroom::recovery",
                error = %ErrorChain::new(error),
                "the recovery folder does not lock, so no copy in it is offered"
            ),
        }
        let copy = RecoveryCopy::claim(folder, &Id::<Self>::unique().to_string())?
            // Only without the folder's lock can another launch have taken the new file.
            .ok_or(io::ErrorKind::ResourceBusy)?;
        Ok(OpenedRecovery {
            recovery: Self {
                copy,
                stands: false,
                written: None,
                wrote_at: None,
                writing: None,
                landed: None,
                failed: false,
                restored: None,
            },
            left,
            unread,
        })
    }

    /// Write the copy of `open` when it holds unsaved work the last one lacks and that one is
    /// [`INTERVAL`] old, and remove it once there is none.
    pub(crate) fn tick(
        &mut self,
        open: &OpenDocument,
        library: &Library,
        now: Duration,
    ) -> RecoveryTick {
        if !open.is_dirty() {
            self.remove();
            return RecoveryTick {
                due: None,
                landed: mem::take(&mut self.failed).then_some(Ok(())),
            };
        }
        if self.writing.as_ref().is_some_and(JoinHandle::is_finished) {
            self.land();
        }
        let landed = self.landed.take().filter(|landed| {
            let had_failed = mem::replace(&mut self.failed, landed.is_err());
            had_failed || self.failed
        });
        RecoveryTick {
            due: self.write_due(open, library, now),
            landed,
        }
    }

    /// Start a write of `open`, which holds unsaved work, where one is due. How long until there is
    /// more to do.
    fn write_due(
        &mut self,
        open: &OpenDocument,
        library: &Library,
        now: Duration,
    ) -> Option<Duration> {
        if self.writing.is_some() {
            return Some(WRITE_POLL);
        }
        let revision = open.content_revision();
        if self.written == Some(revision) {
            return None;
        }
        if let Some(wrote_at) = self.wrote_at
            && now < wrote_at + INTERVAL
        {
            return Some(wrote_at + INTERVAL - now);
        }
        self.wrote_at = Some(now);
        self.stands = true;
        self.written = Some(revision);
        let document = open.document();
        let contents = RecoveryFile {
            on_disk: open
                .on_disk()
                .filter(|on_disk| on_disk.path.to_str().is_some())
                .cloned(),
            manifest: document.graphs.manifest(library),
            document: document.clone(),
        };
        let path = self.copy.file.clone();
        self.writing = Some(thread::spawn("recovery-write", move || {
            write(&contents, path)
        }));
        Some(WRITE_POLL)
    }

    /// Take over the copy `left` came from: the session's own is written at the next tick, and then
    /// that one goes. What it held.
    pub(crate) fn restore(&mut self, left: LeftBehind) -> RecoveryFile<ReadDocument> {
        let LeftBehind { copy, contents } = left;
        self.remove();
        self.restored = Some(copy);
        self.wrote_at = None;
        *contents
    }

    /// Drop the copy: the document was saved, discarded or replaced.
    pub(crate) fn remove(&mut self) {
        self.land();
        self.landed = None;
        self.written = None;
        if mem::take(&mut self.stands) {
            self.copy.clear();
        }
        if let Some(restored) = self.restored.take() {
            restored.remove();
        }
    }

    /// Wait for the write in flight, and keep its outcome.
    fn land(&mut self) {
        let Some(writing) = self.writing.take() else {
            return;
        };
        let landed = writing.join().expect("a recovery write does not panic");
        if landed.is_err() {
            self.written = None;
        } else if let Some(restored) = self.restored.take() {
            restored.remove();
        }
        self.landed = Some(landed);
    }
}

impl Drop for Recovery {
    /// Work that was neither saved nor discarded stays for the next launch.
    fn drop(&mut self) {
        self.land();
        // No tick is left to say it.
        if let Some(Err(error)) = &self.landed {
            tracing::warn!(
                target: "darkroom::recovery",
                error = %ErrorChain::new(error),
                "the recovery copy was not written"
            );
        }
        if !self.stands {
            self.copy.remove();
        }
    }
}

impl LeftBehind {
    /// The name of the file it was a document of; `None` for one never saved.
    pub(crate) fn file_name(&self) -> Option<&str> {
        self.contents.on_disk.as_ref()?.path.file_name()?.to_str()
    }

    pub(crate) fn remove(self) {
        self.copy.remove();
    }
}

fn write(contents: &RecoveryFile<Document>, path: PathBuf) -> Result<(), DocumentSaveError> {
    let text = document::encode_text(contents, &path)?;
    fs::publish_bytes(&path, &text, PublicationMode::Durable)
        .map_err(|source| DocumentSaveError::Publish { path, source })
}

/// The copies in `folder` no session holds, the newest first and at most [`LEFT_COUNT_MAX`]; the
/// rest are removed, and so is what a crash left with no copy. One that could not be claimed goes
/// to `unread`, and the others are claimed all the same.
fn claim_left(folder: &Path, unread: &mut Vec<UnreadCopy>) -> Vec<RecoveryCopy> {
    let mut unclaimed = |path: PathBuf, error| {
        unread.push(UnreadCopy {
            path,
            error: UnreadCopyError::Claim(error),
        });
    };
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => {
            unclaimed(folder.to_path_buf(), error);
            return Vec::new();
        }
    };
    let mut sessions: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for entry in entries {
        let name = match entry {
            Ok(entry) => entry.file_name(),
            Err(error) => {
                unclaimed(folder.to_path_buf(), error);
                continue;
            }
        };
        if let Some(name) = name.to_str()
            && let Some(id) = session_of(name)
        {
            sessions
                .entry(id.to_owned())
                .or_default()
                .push(folder.join(name));
        }
    }
    let mut left = Vec::new();
    for (id, files) in sessions {
        let copy = match RecoveryCopy::claim(folder, &id) {
            Ok(Some(copy)) => copy,
            Ok(None) => continue,
            Err(error) => {
                unclaimed(recovery_copy::file(folder, &id), error);
                continue;
            }
        };
        for temporary in files.iter().filter(|file| is_temporary(file)) {
            recovery_copy::remove(temporary);
        }
        match fs::metadata(&copy.file).and_then(|metadata| metadata.modified()) {
            Ok(modified) => left.push((modified, copy)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => copy.remove(),
            Err(error) => unclaimed(copy.file, error),
        }
    }
    left.sort_by_key(|&(modified, _)| Reverse(modified));
    for (_, copy) in left.drain(LEFT_COUNT_MAX.min(left.len())..) {
        copy.remove();
    }
    left.into_iter().map(|(_, copy)| copy).collect()
}

/// The id of the session `name` is a file of: a UUID, then a dot.
fn session_of(name: &str) -> Option<&str> {
    let (id, _) = name.split_once('.')?;
    let is_id = id.len() == 36
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-');
    is_id.then_some(id)
}

fn is_temporary(file: &Path) -> bool {
    file.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| fs::temporary_destination(name).is_some())
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use common::internals;
    use scenarium::Library;

    use crate::core::open_document::OpenDocument;
    use crate::core::recovery::{OpenedRecovery, Recovery};

    impl Recovery {
        pub(crate) const fn holds_restored(&self) -> bool {
            self.restored.is_some()
        }

        pub(crate) fn file(&self) -> &Path {
            &self.copy.file
        }

        /// Wait for the write in flight, which the next tick hands on.
        pub(crate) fn finish_write(&mut self) {
            self.land();
        }
    }

    /// What a session that crashed with `open` unsaved leaves in `folder`, written `written` after
    /// the epoch.
    pub(crate) fn leave_behind(folder: &Path, open: &OpenDocument, written: Duration) {
        let OpenedRecovery {
            mut recovery, left, ..
        } = Recovery::open(folder).unwrap();
        drop(left);
        let library = Library::default();
        recovery.tick(open, &library, Duration::ZERO);
        recovery.land();
        internals::open_write(recovery.file())
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + written)
            .unwrap();
    }
}

#[cfg(test)]
mod tests;
