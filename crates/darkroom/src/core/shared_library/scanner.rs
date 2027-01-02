//! [`LibraryScanner`]: the library as the last scan read it, kept current off the frame.
//!
//! # Decisions
//!
//! - **The folder is watched through [`FolderWatch`]**, so a library file another window writes is
//!   listed again with no restart. Refused: a poll of the files' times, which reads the disk every
//!   frame or answers late.
//! - **Every disk call is on the scan's thread**, the watch's making too, as a share can hold one
//!   for long.
//! - **A scan nobody waits for stops**, as a folder let go for another may hold archives that take
//!   minutes to unpack.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{CancelToken, FolderWatch, FolderWatchError, WatchDepth};

use crate::core::off_frame::OffFrame;
use crate::core::shared_library::{ScanProblem, SharedLibrary};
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
    /// [`LibraryScanner::rescan`] was called and no scan has started since, so one that lands
    /// first may hold the files as they were.
    rescan_asked: bool,
    /// `None` until the first scan makes it, while a scan holds it, and where the system gives
    /// none: the folder is then read at start alone.
    watch: Option<FolderWatch>,
    pending: Option<PendingScan>,
}

/// A scan on its thread. Dropped, it is told to stop.
#[derive(Debug)]
struct PendingScan {
    /// `None` from one told to stop.
    landed: OffFrame<Option<Landed>>,
    cancel: CancelToken,
}

impl Drop for PendingScan {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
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
    /// watch, and the library is [outdated](SharedLibrary::outdated) until it lands; none drops
    /// both.
    pub(crate) fn follow(&mut self, folder: Option<&Path>) {
        if self.followed.as_ref().map(|followed| &*followed.folder) == folder {
            return;
        }
        // Emptied, a generation on, so no value cached off the old folder reads as current.
        self.library = SharedLibrary {
            generation: self.library.generation + 1,
            has_folder: folder.is_some(),
            outdated: folder.is_some(),
            ..SharedLibrary::default()
        };
        self.followed = folder.map(|folder| Followed {
            folder: folder.to_path_buf(),
            changed: Arc::new(AtomicBool::new(true)),
            rescan_asked: false,
            watch: None,
            pending: None,
        });
    }

    /// Ask for a scan at the next poll, as a file of the folder is known to have changed: the library
    /// is [outdated](SharedLibrary::outdated) until it lands. With no folder followed there is none.
    pub(crate) fn rescan(&mut self) {
        if let Some(followed) = &mut self.followed {
            followed.changed.store(true, Ordering::Relaxed);
            followed.rescan_asked = true;
            self.library.outdated = true;
            (self.wake)();
        }
    }

    /// Whether a scan runs or the next poll starts one.
    pub(crate) fn is_scanning(&self) -> bool {
        self.followed.as_ref().is_some_and(|followed| {
            followed.pending.is_some() || followed.changed.load(Ordering::Relaxed)
        })
    }

    /// Take a finished scan in and start the one the folder's changes asked for. Once a frame;
    /// `true` when the library changed.
    pub(crate) fn poll(&mut self) -> bool {
        let Some(followed) = &mut self.followed else {
            return false;
        };
        let pending = followed.pending.as_ref();
        let scanned = pending
            .and_then(|scan| scan.landed.poll())
            .map(|landed| landed.expect("a scan stops once it is dropped"));
        let landed = scanned.is_some();
        if let Some(Landed { mut library, watch }) = scanned {
            library.generation = self.library.generation + 1;
            library.outdated = followed.rescan_asked;
            self.library = library;
            followed.watch = watch;
            followed.pending = None;
        }
        if followed.pending.is_none() && followed.changed.swap(false, Ordering::Relaxed) {
            followed.pending = Some(followed.start_scan(&self.wake));
        }
        landed
    }
}

impl Followed {
    /// Scan the folder off the frame. The watch is there before the scan reads, so no change falls
    /// between them.
    fn start_scan(&mut self, wake: &Wake) -> PendingScan {
        self.rescan_asked = false;
        let watch = self.watch.take();
        let (folder, changed, on_change) = (
            self.folder.clone(),
            Arc::clone(&self.changed),
            Arc::clone(wake),
        );
        let cancel = CancelToken::new();
        let stop = cancel.clone();
        let landed = OffFrame::spawn("library-scan", Arc::clone(wake), move || {
            let watch = watch.map_or_else(|| watch_folder(&folder, changed, on_change), Ok);
            let mut library = SharedLibrary::scan(&folder, &stop)?;
            let watch = watch
                .map_err(|error| library.problems.push(ScanProblem::Unwatched(error)))
                .ok();
            Some(Landed { library, watch })
        });
        PendingScan { landed, cancel }
    }
}

/// A watch of `folder` that marks it changed and wakes the window.
fn watch_folder(
    folder: &Path,
    changed: Arc<AtomicBool>,
    wake: Wake,
) -> Result<FolderWatch, FolderWatchError> {
    FolderWatch::new(folder, WatchDepth::Folder, move || {
        changed.store(true, Ordering::Relaxed);
        wake();
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    use common::{TempDir, fs};
    use glam::Vec2;
    use scenarium::{Compound, CompoundId, ConstValue, Interface, Library};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use crate::core::document::internals::{DocumentFixture, library_file};
    use crate::core::document_file;
    use crate::core::document_file::internals::save;
    use crate::core::shared_library::Listing;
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
    /// that takes its place in the folder afterwards is listed. Until the first scan lands nothing
    /// is told of a compound, as it may be there.
    #[test]
    fn a_followed_folder_is_scanned_and_scanned_again_as_it_changes() {
        let dir = TempDir::new("darkroom-scanner");
        let folder = dir.join("library");
        fs::create_dir(&folder).unwrap();
        let denoise = Compound::new("Denoise", Interface::default());
        let file = library_file(CompoundId::from_u128(1), denoise);
        let written = dir.join("a.darkroom");
        save(&file, &Library::default(), &written);

        let (mut scanner, wakes) = scanner();
        assert_eq!(scanner.library().generation, 0);
        scanner.follow(Some(&folder));
        assert_eq!(scanner.library().generation, 1);
        assert!(scanner.library().has_folder());
        let id = CompoundId::from_u128(1);
        let listing =
            |scanner: &LibraryScanner| format!("{:?}", scanner.library().listing(id, None));
        assert_eq!(listing(&scanner), "Outdated");
        poll_until(&mut scanner, &wakes, |_| true);
        assert_eq!(scanner.library().generation, 2);
        assert_eq!(listing(&scanner), "Absent");
        assert!(scanner.library().has_folder());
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

    /// A rescan outdates the library until one started after it lands: a scan under way may have
    /// read the files as they were. It wakes the window, which polls.
    #[test]
    fn a_rescan_outdates_the_library_until_it_lands() {
        let dir = TempDir::new("darkroom-scanner-rescan");
        let id = CompoundId::from_u128(1);
        let (mut scanner, wakes) = scanner();
        assert!(!scanner.is_scanning());
        scanner.rescan();
        assert!(!scanner.is_scanning(), "no folder is followed");
        scanner.follow(Some(dir.path()));
        assert!(scanner.is_scanning(), "the next poll starts one");
        assert!(!scanner.poll());
        scanner.rescan();
        wakes
            .try_recv()
            .expect("a rescan wakes, or the scan under way did");
        let outdated = |scanner: &LibraryScanner| {
            matches!(scanner.library().listing(id, None), Listing::Outdated)
        };
        assert!(outdated(&scanner));
        poll_until(&mut scanner, &wakes, |_| true);
        assert!(outdated(&scanner), "it was under way");
        assert!(scanner.is_scanning());
        poll_until(&mut scanner, &wakes, |_| true);
        assert!(!outdated(&scanner));
    }

    /// An archive that bundles a file of another content than its name says is refused at each scan,
    /// and what the scan stages to find out asks for no other: the folder comes to rest.
    #[test]
    fn a_refused_entry_does_not_scan_the_folder_for_ever() {
        let dir = TempDir::new("darkroom-scanner-refused");
        let folder = dir.join("library");
        fs::create_dir(&folder).unwrap();
        let name = format!("resources/{}/a.fits", blake3::hash(b"named").to_hex());
        let mut fixture = DocumentFixture::default();
        let ghost = fixture.ghost_node_at(Vec2::ZERO);
        fixture.bind_ghost_node(ghost, ConstValue::FsPaths(vec![name.clone()]));
        let plain = dir.join("plain.darkroom");
        document_file::test_internals::write_unchecked(&fixture.document, &plain);
        let text = fs::read(&plain).unwrap();
        let mut zip = ZipWriter::new(fs::create(folder.join("a.darkroomz")).unwrap());
        for (entry, bytes) in [("document.ron", &*text), (&name, b"held")] {
            zip.start_file(entry, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        let (mut scanner, wakes) = scanner();
        scanner.follow(Some(&folder));
        poll_until(&mut scanner, &wakes, |_| true);
        assert_eq!(scanner.library().problems().len(), 1);
        // Each wait hears what the last scan's own writes raised, if anything.
        let mut scans = 0;
        while wakes.recv_timeout(Duration::from_millis(200)).is_ok() {
            scans += usize::from(scanner.poll());
            assert!(scans < 5, "each scan asks for the next");
        }
    }

    /// A scan of a folder no longer followed is told to stop, and lands nowhere.
    #[test]
    fn a_folder_let_go_leaves_the_library_empty() {
        let dir = TempDir::new("darkroom-scanner-gone");
        let (mut scanner, wakes) = scanner();
        scanner.follow(Some(dir.path()));
        assert!(!scanner.poll(), "a scan started has not landed");
        let pending = scanner.followed.as_ref().unwrap().pending.as_ref();
        let cancel = pending.unwrap().cancel.clone();
        assert!(!cancel.is_cancelled());
        scanner.follow(None);
        assert!(cancel.is_cancelled());
        assert!(!scanner.library().has_folder());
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
