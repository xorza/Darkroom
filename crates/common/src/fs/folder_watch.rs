//! [`FolderWatch`]: the one owner of what "this folder changed" means.
//!
//! # Decisions
//!
//! - **The system's events, and a look at the folder every 5 s.** No system reports a parent
//!   renamed or a mount over the path, and inotify and `ReadDirectoryChangesW` end with the folder
//!   they watch, so a folder deleted and made again would stay unheard. VS Code looks at a path
//!   that is gone as often ([5007
//!   ms](https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/node/watcher/baseWatcher.ts)).
//!   Refused: polling alone, which reads the whole folder for ever; a watch of the parent folder,
//!   which misses a mount and may be large or not readable.
//! - **Events that change content alone.** notify's default also hears each open, so a reader of
//!   the folder would hear itself. Refused: a filter at each caller, which each must get right.
//! - **A folder's own time is not content.** Windows reports a folder below the watched one as
//!   written when an entry in it is made or removed, which a [`WatchDepth::Folder`] watch hears on
//!   no other system, and a [`WatchDepth::Tree`] one hears as the entry's own event.

use std::convert::Infallible;
use std::fmt::{self, Debug, Formatter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime};

use notify::event::ModifyKind;
use notify::{
    Config, Event, EventHandler, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode,
    Watcher,
};

use crate::error_chain::ErrorChain;
use crate::fs::file_identity::FileId;
use crate::{platform, thread};

/// The mask lets events the system says it lost through, whatever it holds.
const CONTENT: EventKindMask = EventKindMask::CREATE
    .union(EventKindMask::REMOVE)
    .union(EventKindMask::MODIFY_DATA)
    .union(EventKindMask::MODIFY_NAME);

const CHECK_EVERY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchDepth {
    /// The entries of the folder itself.
    Folder,
    /// Those of every folder below it too.
    Tree,
}

impl WatchDepth {
    const fn recursive_mode(self) -> RecursiveMode {
        match self {
            Self::Folder => RecursiveMode::NonRecursive,
            Self::Tree => RecursiveMode::Recursive,
        }
    }
}

/// Tells its `on_change` whenever what the folder of a path holds may have changed: an entry made,
/// removed, renamed or written, the folder itself gone, back or replaced, and events the system
/// says it lost. Never for a read or for attributes alone, but on Windows, which reports those as
/// a write. A call under way as the watch is dropped still ends.
#[derive(Debug)]
pub struct FolderWatch {
    folder: PathBuf,
    depth: WatchDepth,
    /// Dropped, it ends the `folder-watch` thread. Nothing joins it, as a share that went away can
    /// hold its check for long.
    _alive: mpsc::Sender<Infallible>,
}

#[derive(Debug, thiserror::Error)]
pub enum FolderWatchError {
    #[error("the system gives no folder watch")]
    Create(#[source] notify::Error),
    #[error("cannot watch {folder:?}")]
    Register {
        folder: PathBuf,
        #[source]
        source: notify::Error,
    },
}

impl FolderWatch {
    /// A folder that is not there is waited for. Blocks on the file system. `on_change` runs on a
    /// thread of the watch and must not block it.
    pub fn new(
        folder: impl Into<PathBuf>,
        depth: WatchDepth,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, FolderWatchError> {
        Self::checked_every(CHECK_EVERY, folder.into(), depth, Arc::new(on_change))
    }

    fn checked_every(
        interval: Duration,
        folder: PathBuf,
        depth: WatchDepth,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, FolderWatchError> {
        let mut keeper = Keeper {
            folder: folder.clone(),
            depth,
            on_change,
            armed: None,
            refused: false,
        };
        keeper.arm()?;
        let (alive, ended) = mpsc::channel::<Infallible>();
        thread::spawn("folder-watch", move || {
            while matches!(ended.recv_timeout(interval), Err(RecvTimeoutError::Timeout)) {
                keeper.check();
            }
        });
        Ok(Self {
            folder,
            depth,
            _alive: alive,
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub const fn depth(&self) -> WatchDepth {
        self.depth
    }
}

/// Which folder a path names. The creation time tells a folder made again from the one it
/// replaced where the system gives the new one the freed inode, as ext4 can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FolderId {
    file_id: Option<FileId>,
    created: Option<SystemTime>,
}

impl FolderId {
    /// `None` when nothing is there, or what is there is no folder.
    fn of(path: &Path) -> Option<Self> {
        let observed = platform::observe(path).ok()?;
        observed.metadata.is_dir().then(|| Self {
            file_id: observed.stated.file_id,
            created: observed.metadata.created().ok(),
        })
    }
}

/// The system's watch of the folder that was there when it was made.
#[derive(Debug)]
struct Armed {
    id: FolderId,
    /// Set by the system's word that the watch itself failed.
    broken: Arc<AtomicBool>,
    _watcher: RecommendedWatcher,
}

/// What the `folder-watch` thread owns: it holds a watch of the folder as it now is.
struct Keeper {
    folder: PathBuf,
    depth: WatchDepth,
    on_change: Arc<dyn Fn() + Send + Sync>,
    armed: Option<Armed>,
    /// The last arming failed and said so, so the next failure does not.
    refused: bool,
}

impl Debug for Keeper {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keeper")
            .field("folder", &self.folder)
            .field("depth", &self.depth)
            .field("armed", &self.armed)
            .field("refused", &self.refused)
            .finish_non_exhaustive()
    }
}

impl Keeper {
    /// Watch the folder, if it is there. Its id is read first, so one swapped in while the watch
    /// is made differs at the next check.
    fn arm(&mut self) -> Result<(), FolderWatchError> {
        self.armed = None;
        let Some(id) = FolderId::of(&self.folder) else {
            return Ok(());
        };
        let broken = Arc::new(AtomicBool::new(false));
        let handler = {
            let (folder, broken) = (self.folder.clone(), Arc::clone(&broken));
            let on_change = Arc::clone(&self.on_change);
            move |event: notify::Result<Event>| match event {
                Ok(event) => {
                    if !is_folder_time(&event) {
                        on_change();
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        folder = %folder.display(),
                        error = %ErrorChain::new(&error),
                        "a folder watch failed"
                    );
                    if error.paths.is_empty() || error.paths.contains(&folder) {
                        broken.store(true, Ordering::Relaxed);
                    }
                }
            }
        };
        match watcher(&self.folder, self.depth, handler) {
            Ok(watcher) => {
                self.armed = Some(Armed {
                    id,
                    broken,
                    _watcher: watcher,
                });
                Ok(())
            }
            // Gone since its id was read: waited for, as one that was never there.
            Err(_) if FolderId::of(&self.folder).is_none() => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Arm again when the folder is another one or the watch broke, and call `on_change` after, so
    /// what changed in between is heard.
    fn check(&mut self) {
        let was_armed = self.armed.is_some();
        let stands = match &self.armed {
            Some(armed) => {
                !armed.broken.load(Ordering::Relaxed)
                    && FolderId::of(&self.folder) == Some(armed.id)
            }
            None => FolderId::of(&self.folder).is_none(),
        };
        if stands {
            return;
        }
        match self.arm() {
            Ok(()) => self.refused = false,
            Err(error) => {
                if !self.refused {
                    tracing::warn!(
                        folder = %self.folder.display(),
                        error = %ErrorChain::new(&error),
                        "a folder is not watched"
                    );
                }
                self.refused = true;
            }
        }
        if was_armed || self.armed.is_some() {
            (self.on_change)();
        }
    }
}

/// Whether `event` says that a folder was written, as Windows does when an entry in it is made or
/// removed: a write it does not tell from any other modification.
fn is_folder_time(event: &Event) -> bool {
    event.kind == EventKind::Modify(ModifyKind::Any)
        && !event.paths.is_empty()
        && event.paths.iter().all(|path| path.is_dir())
}

/// The system's watcher of `folder`, which hands `handler` the events [`CONTENT`] names.
fn watcher(
    folder: &Path,
    depth: WatchDepth,
    handler: impl EventHandler,
) -> Result<RecommendedWatcher, FolderWatchError> {
    let config = Config::default().with_event_kinds(CONTENT);
    let mut watcher = RecommendedWatcher::new(handler, config).map_err(FolderWatchError::Create)?;
    watcher
        .watch(folder, depth.recursive_mode())
        .map_err(|source| FolderWatchError::Register {
            folder: folder.to_path_buf(),
            source,
        })?;
    Ok(watcher)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    use notify::event::{
        AccessKind, AccessMode, CreateKind, DataChange, MetadataKind, ModifyKind, RemoveKind,
        RenameMode,
    };
    use notify::{Event, EventKind};

    use crate::TempDir;
    use crate::fs::folder_watch::{CONTENT, FolderWatch, WatchDepth, is_folder_time, watcher};

    /// The bound is for a hang alone.
    const PATIENCE: Duration = Duration::from_secs(10);

    #[test]
    fn content_is_what_a_write_changes_and_what_the_system_lost() {
        for (kind, heard) in [
            (EventKind::Create(CreateKind::File), true),
            (EventKind::Remove(RemoveKind::File), true),
            (
                EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                true,
            ),
            (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), true),
            // Windows reports each write so, and lost events come as `Other`.
            (EventKind::Modify(ModifyKind::Any), true),
            (EventKind::Other, true),
            (
                EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime)),
                false,
            ),
            (EventKind::Access(AccessKind::Open(AccessMode::Any)), false),
            (
                EventKind::Access(AccessKind::Close(AccessMode::Write)),
                false,
            ),
        ] {
            assert_eq!(CONTENT.matches(&kind), heard, "{kind:?}");
        }
    }

    /// A write of a folder is an entry of it made or removed; one of a file, and events the system
    /// lost, are content, and so is a folder made.
    #[test]
    fn a_folder_written_is_its_time_alone() {
        let dir = TempDir::new("common-folder-watch-time");
        let (folder, file) = (dir.join("folder"), dir.join("file"));
        fs::create_dir(&folder).unwrap();
        fs::write(&file, b"x").unwrap();
        let modified = EventKind::Modify(ModifyKind::Any);
        for (kind, paths, time_alone) in [
            (modified, vec![&folder], true),
            (modified, vec![&file], false),
            (modified, vec![&folder, &file], false),
            (modified, vec![], false),
            (EventKind::Create(CreateKind::Folder), vec![&folder], false),
            (EventKind::Remove(RemoveKind::Folder), vec![&folder], false),
        ] {
            let mut event = Event::new(kind);
            event.paths = paths.into_iter().cloned().collect();
            assert_eq!(is_folder_time(&event), time_alone, "{event:?}");
        }
    }

    /// Everything the system reports up to a file made last: a reader of the folder is not in it.
    #[test]
    fn a_read_of_the_folder_is_not_heard() {
        let dir = TempDir::new("common-folder-watch-read");
        let file = dir.join("file");
        fs::write(&file, b"x").unwrap();
        let (post, events) = mpsc::channel();
        let _watcher = watcher(dir.path(), WatchDepth::Folder, move |event| {
            post.send(event).ok();
        })
        .unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        fs::read(&file).unwrap();
        fs::write(dir.join("sentinel"), b"x").unwrap();
        loop {
            let event = events.recv_timeout(PATIENCE).unwrap().unwrap();
            assert!(!matches!(event.kind, EventKind::Access(_)), "{event:?}");
            if event.paths.iter().any(|path| path.ends_with("sentinel")) {
                break;
            }
        }
    }

    fn watch(dir: &std::path::Path) -> (FolderWatch, Receiver<()>) {
        let (post, calls) = mpsc::channel();
        let on_change = move || {
            post.send(()).ok();
        };
        let watch = FolderWatch::checked_every(
            Duration::from_millis(10),
            dir.to_path_buf(),
            WatchDepth::Folder,
            Arc::new(on_change),
        )
        .unwrap();
        (watch, calls)
    }

    /// Wait for a call, then take those that follow it, so the next wait hears the next change.
    fn heard(calls: &Receiver<()>, what: &str) {
        calls
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|error| panic!("{what} was not heard: {error}"));
        while calls.recv_timeout(Duration::from_millis(100)).is_ok() {}
    }

    /// A folder is heard as it appears, goes, comes back and changes after, whichever came first.
    #[test]
    fn a_watch_outlives_its_folder() {
        let dir = TempDir::new("common-folder-watch-again");
        let folder = dir.join("watched");
        let (watch, calls) = watch(&folder);
        assert_eq!(watch.folder(), folder);
        assert_eq!(watch.depth(), WatchDepth::Folder);

        fs::create_dir(&folder).unwrap();
        heard(&calls, "the folder made");
        fs::remove_dir(&folder).unwrap();
        heard(&calls, "the folder deleted");
        fs::create_dir(&folder).unwrap();
        heard(&calls, "the folder made again");
        fs::write(folder.join("file"), b"x").unwrap();
        heard(&calls, "a file in the new folder");

        // The thread drops the last sender once the watch is gone.
        drop(watch);
        while calls.recv_timeout(PATIENCE).is_ok() {}
    }
}
