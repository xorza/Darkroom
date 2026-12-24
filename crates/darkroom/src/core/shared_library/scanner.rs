//! [`LibraryScanner`]: the library as the last scan read it, kept current off the frame.
//!
//! # Decisions
//!
//! - **The folder is watched through [`FolderWatch`]**, so a library file another window writes is
//!   listed again with no restart. Refused: a poll of the files' times, which reads the disk every
//!   frame or answers late.
//! - **Every disk call is on the scan's thread**, the watch's making too, as a share can hold one
//!   for long.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use common::{ErrorChain, FolderWatch, WatchDepth, thread};

use crate::core::shared_library::{SharedLibrary, scan};
use crate::core::wake::Wake;

/// The library folder's scan: the library the last one read, and the folder it follows. One scan
/// runs at a time; changes while it runs coalesce into one more.
pub(crate) struct LibraryScanner {
    followed: Option<Followed>,
    library: SharedLibrary,
    wake: Wake,
}

#[derive(Debug)]
struct Followed {
    folder: PathBuf,
    /// Set by the watch when the folder changes; the next poll starts a scan.
    changed: Arc<AtomicBool>,
    /// `None` until the first scan makes it, while a scan holds it, and where the system gives
    /// none: the folder is then read at start alone.
    watch: Option<FolderWatch>,
    pending: Option<Receiver<Landed>>,
}

/// What a scan's thread hands back.
#[derive(Debug)]
struct Landed {
    library: SharedLibrary,
    watch: Option<FolderWatch>,
}

impl fmt::Debug for LibraryScanner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryScanner")
            .field("followed", &self.followed)
            .field("library", &self.library)
            .finish_non_exhaustive()
    }
}

impl LibraryScanner {
    pub(crate) fn new(wake: Wake) -> Self {
        Self {
            followed: None,
            library: SharedLibrary::default(),
            wake,
        }
    }

    pub(crate) const fn library(&self) -> &SharedLibrary {
        &self.library
    }

    /// Follow `folder`, the preference as it stands: the next poll starts a new folder's scan and
    /// watch; none drops both.
    pub(crate) fn follow(&mut self, folder: Option<&Path>) {
        if self.followed.as_ref().map(|followed| &*followed.folder) == folder {
            return;
        }
        // Emptied, a generation on, so no value cached off the old folder reads as current.
        self.library = SharedLibrary {
            generation: self.library.generation + 1,
            ..SharedLibrary::default()
        };
        self.followed = folder.map(|folder| Followed {
            folder: folder.to_path_buf(),
            changed: Arc::new(AtomicBool::new(true)),
            watch: None,
            pending: None,
        });
    }

    /// Ask for a scan at the next poll, as the watch does; with no folder followed there is none.
    pub(crate) fn rescan(&self) {
        if let Some(followed) = &self.followed {
            followed.changed.store(true, Ordering::Relaxed);
        }
    }

    /// Take a finished scan in and start the one the folder's changes asked for. Once a frame;
    /// `true` when the library changed.
    pub(crate) fn poll(&mut self) -> bool {
        let Some(followed) = &mut self.followed else {
            return false;
        };
        let mut landed = false;
        if let Some(pending) = &followed.pending {
            match pending.try_recv() {
                Ok(Landed { mut library, watch }) => {
                    library.generation = self.library.generation + 1;
                    self.library = library;
                    followed.watch = watch;
                    followed.pending = None;
                    landed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => followed.pending = None,
            }
        }
        if followed.pending.is_none() && followed.changed.swap(false, Ordering::Relaxed) {
            followed.pending = Some(followed.start_scan(&self.wake));
        }
        landed
    }
}

impl Followed {
    /// Scan the folder on a thread of its own, which posts what it read and wakes the window. The
    /// watch is there before the scan reads, so no change falls between them.
    fn start_scan(&mut self, wake: &Wake) -> Receiver<Landed> {
        let (post, landed) = mpsc::channel();
        let watch = self.watch.take();
        let (folder, changed, wake) = (
            self.folder.clone(),
            Arc::clone(&self.changed),
            Arc::clone(wake),
        );
        thread::spawn("library-scan", move || {
            let watch = watch.or_else(|| watch_folder(&folder, changed, Arc::clone(&wake)));
            let library = scan(&folder);
            // A scanner that follows another folder now reads no result.
            post.send(Landed { library, watch }).ok();
            wake();
        });
        landed
    }
}

/// A watch of `folder` that marks it changed and wakes the window.
fn watch_folder(folder: &Path, changed: Arc<AtomicBool>, wake: Wake) -> Option<FolderWatch> {
    FolderWatch::new(folder, WatchDepth::Folder, move || {
        changed.store(true, Ordering::Relaxed);
        wake();
    })
    .inspect_err(|error| {
        tracing::warn!(error = %ErrorChain::new(error), "the library folder is not watched");
    })
    .ok()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    use common::{TempDir, fs};
    use scenarium::{Compound, CompoundId, Interface, Library};

    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::io::document;
    use crate::core::io::document::Replace;
    use crate::core::io::document::saved_paths::SavedPaths;
    use crate::core::shared_library::scanner::LibraryScanner;

    /// A scanner and what its wake sends.
    fn scanner() -> (LibraryScanner, Receiver<()>) {
        let (post, wakes) = mpsc::channel();
        let wake = Arc::new(move || {
            post.send(()).ok();
        });
        (LibraryScanner::new(wake), wakes)
    }

    /// Poll at each wake until the library `done` names lands. The bound is for a hang alone.
    fn poll_until(
        scanner: &mut LibraryScanner,
        wakes: &Receiver<()>,
        done: impl Fn(&LibraryScanner) -> bool,
    ) {
        while !(scanner.poll() && done(scanner)) {
            wakes.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    }

    /// A followed folder empties the library a generation on, its scan lands one more, and a file
    /// that takes its place in the folder afterwards is listed.
    #[test]
    fn a_followed_folder_is_scanned_and_scanned_again_as_it_changes() {
        let dir = TempDir::new("darkroom-scanner");
        let folder = dir.join("library");
        fs::create_dir(&folder).unwrap();
        let mut fixture = DocumentFixture::default();
        let id = CompoundId::from_u128(1);
        insert_compound(
            &mut fixture.document,
            id,
            Compound::new("Denoise", Interface::default()),
        );
        fixture.document.sides.get_mut(&id).unwrap().shared = true;
        let written = dir.join("a.darkroom");
        document::save(
            &fixture.document,
            &Library::default(),
            &written,
            SavedPaths::Relative,
            Replace::Any,
        )
        .unwrap();

        let (mut scanner, wakes) = scanner();
        assert_eq!(scanner.library().generation, 0);
        scanner.follow(Some(&folder));
        assert_eq!(scanner.library().generation, 1);
        poll_until(&mut scanner, &wakes, |_| true);
        assert_eq!(scanner.library().generation, 2);
        assert!(scanner.library().entries().is_empty());

        fs::rename(&written, folder.join("a.darkroom")).unwrap();
        poll_until(&mut scanner, &wakes, |scanner| {
            !scanner.library().entries().is_empty()
        });
        assert_eq!(scanner.library().entries()[0].name, "Denoise");

        // The same folder again is no change.
        let generation = scanner.library().generation;
        scanner.follow(Some(&folder));
        assert_eq!(scanner.library().generation, generation);
    }

    /// A scan of a folder no longer followed lands nowhere.
    #[test]
    fn a_folder_let_go_leaves_the_library_empty() {
        let dir = TempDir::new("darkroom-scanner-gone");
        let (mut scanner, wakes) = scanner();
        scanner.follow(Some(dir.path()));
        assert!(!scanner.poll(), "a scan started has not landed");
        scanner.follow(None);
        assert_eq!(scanner.library().generation, 2);
        wakes.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!scanner.poll());
        assert_eq!(scanner.library().generation, 2);
        assert!(scanner.library().entries().is_empty());
    }

    #[test]
    fn a_missing_folder_is_a_failure_of_the_scan() {
        let dir = TempDir::new("darkroom-scanner-missing");
        let (mut scanner, wakes) = scanner();
        scanner.follow(Some(&dir.join("missing")));
        poll_until(&mut scanner, &wakes, |_| true);
        assert_eq!(scanner.library().problems().len(), 1);
    }
}
