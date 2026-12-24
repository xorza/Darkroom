//! [`FileJobs`]: a pack, an export or the unpack of an archive that opens, whose files are read,
//! hashed and written off the frame.
//!
//! - **One job at a time**, so its progress is one line and two jobs do not fight over one disk. A
//!   command that would start another is refused with a word on the status bar.
//! - **Only the files' bytes leave the frame.** A pack takes the paths to copy and hands back where
//!   each copy lies; the edit is read off the document as it stands then. An export takes a
//!   document of its own. An open takes the text the frame decoded and hands back the document,
//!   which the frame reconciles with its library.
//! - **A quit cancels a pack or an open and waits for an export**: either left half done changed
//!   nothing, and an export is the file the person asked for.

use std::collections::BTreeSet;
use std::fmt::{self, Display, Formatter};
use std::panic;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;

use common::{CancelToken, ErrorChain, thread};
use scenarium::Manifest;

use crate::core::document::Document;
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::io::document::resources::pack::{self, Copies, PackError};
use crate::core::io::document::{self, Decoded, Loaded, SaveReport};
use crate::core::wake::Wake;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JobKind {
    Pack,
    Export,
    /// The unpack of an archive that opens.
    Open,
}

impl JobKind {
    /// Whether it stops when told to: an export is the file the person asked for.
    pub(crate) const fn takes_cancel(self) -> bool {
        match self {
            Self::Pack | Self::Open => true,
            Self::Export => false,
        }
    }
}

#[derive(Debug)]
pub(crate) enum JobResult {
    /// A pack or an open that was stopped, whatever it had done.
    Cancelled,
    Packed(Result<Copies, PackError>),
    Exported(Result<SaveReport, DocumentSaveError>),
    Opened {
        path: PathBuf,
        loaded: Result<Box<Loaded>, DocumentLoadError>,
    },
}

/// How far a job came, which its thread writes and the frame reads. The default is that of a save
/// on the frame, which nobody watches.
#[derive(Default)]
pub(crate) struct JobProgress {
    pub(crate) cancel: CancelToken,
    done: AtomicUsize,
    count: AtomicUsize,
    wake: Option<Wake>,
}

impl fmt::Debug for JobProgress {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobProgress")
            .field("cancel", &self.cancel)
            .field("done", &self.done)
            .field("count", &self.count)
            .finish_non_exhaustive()
    }
}

impl JobProgress {
    pub(crate) fn watched(wake: Wake) -> Self {
        Self {
            cancel: CancelToken::new(),
            wake: Some(wake),
            ..Self::default()
        }
    }

    /// The job has `count` files to go through, each of which ends in [`Self::advance`].
    pub(crate) fn begin(&self, count: usize) {
        self.count.store(count, Ordering::Relaxed);
        self.wake();
    }

    pub(crate) fn advance(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
        self.wake();
    }

    fn wake(&self) {
        if let Some(wake) = &self.wake {
            wake();
        }
    }
}

/// What the status bar says of a job: `Packing 12 of 100`, the file it is at, and `Packing…` until
/// it knows how many there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JobStatus {
    pub(crate) kind: JobKind,
    pub(crate) done: usize,
    pub(crate) count: usize,
}

impl Display for JobStatus {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self { kind, done, count } = *self;
        f.write_str(match kind {
            JobKind::Pack => "Packing",
            JobKind::Export => "Exporting",
            JobKind::Open => "Opening",
        })?;
        if count == 0 {
            f.write_str("\u{2026}")
        } else {
            write!(f, " {} of {count}", (done + 1).min(count))
        }
    }
}

/// The job that runs, if one does.
pub(crate) struct FileJobs {
    running: Option<FileJob>,
    wake: Wake,
}

impl fmt::Debug for FileJobs {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileJobs")
            .field("running", &self.running)
            .finish_non_exhaustive()
    }
}

impl FileJobs {
    pub(crate) const fn new(wake: Wake) -> Self {
        Self {
            running: None,
            wake,
        }
    }

    pub(crate) fn status(&self) -> Option<JobStatus> {
        self.running.as_ref().map(|job| JobStatus {
            kind: job.kind,
            done: job.progress.done.load(Ordering::Relaxed),
            count: job.progress.count.load(Ordering::Relaxed),
        })
    }

    /// Copy each of `sources` into the resources folder `root`.
    pub(crate) fn start_pack(&mut self, sources: BTreeSet<String>, root: PathBuf) {
        self.start(JobKind::Pack, move |progress| {
            JobResult::Packed(pack::copy_all(&sources, &root, progress))
        });
    }

    /// Write `document` to `path`, bundling each file of `bundled`.
    pub(crate) fn start_export(
        &mut self,
        document: Document,
        manifest: Manifest,
        path: PathBuf,
        bundled: BTreeSet<String>,
    ) {
        self.start(JobKind::Export, move |progress| {
            JobResult::Exported(document::save_bundling(
                &document, &manifest, &path, &bundled, progress,
            ))
        });
    }

    /// Unpack what the archive at `path`, read as `decoded`, still holds, and load its document.
    pub(crate) fn start_open(&mut self, path: PathBuf, decoded: Decoded) {
        self.start(JobKind::Open, move |progress| {
            let loaded = decoded.into_loaded(&path, progress).map(Box::new);
            JobResult::Opened { path, loaded }
        });
    }

    fn start(
        &mut self,
        kind: JobKind,
        body: impl FnOnce(&JobProgress) -> JobResult + Send + 'static,
    ) {
        assert!(self.running.is_none(), "one job runs at a time");
        let progress = Arc::new(JobProgress::watched(Arc::clone(&self.wake)));
        let (post, landed) = mpsc::channel();
        let thread = thread::spawn("resource-job", {
            let progress = Arc::clone(&progress);
            move || {
                let result = body(&progress);
                post.send(result)
                    .expect("a job is joined before its receiver goes");
                progress.wake();
            }
        });
        self.running = Some(FileJob {
            kind,
            progress,
            landed,
            thread: Some(thread),
        });
    }

    /// Stop the job of `kind` that runs, which then changes nothing. Whether one ran that nothing
    /// had stopped yet.
    ///
    /// # Panics
    /// On a kind that takes no cancel.
    pub(crate) fn cancel(&self, kind: JobKind) -> bool {
        assert!(kind.takes_cancel(), "{kind:?} takes no cancel");
        let Some(job) = &self.running else {
            return false;
        };
        let stops = job.kind == kind && !job.progress.cancel.is_cancelled();
        if stops {
            job.progress.cancel.cancel();
        }
        stops
    }

    /// The result of the job that ended, once.
    pub(crate) fn poll(&mut self) -> Option<JobResult> {
        let job = self.running.as_mut()?;
        let result = job.landed()?;
        let cancelled = job.progress.cancel.is_cancelled();
        self.running = None;
        Some(if cancelled {
            JobResult::Cancelled
        } else {
            result
        })
    }
}

/// A job on its thread. Dropped, a pack and an open are cancelled and an export left to finish, and
/// the thread is joined.
#[derive(Debug)]
struct FileJob {
    kind: JobKind,
    progress: Arc<JobProgress>,
    landed: Receiver<JobResult>,
    /// Taken by the join alone.
    thread: Option<JoinHandle<()>>,
}

impl FileJob {
    fn landed(&mut self) -> Option<JobResult> {
        match self.landed.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                let thread = self.thread.take().expect("a job that runs has its thread");
                match thread.join() {
                    Ok(()) => unreachable!("a job posts its result before it ends"),
                    Err(panicked) => panic::resume_unwind(panicked),
                }
            }
        }
    }
}

impl Drop for FileJob {
    fn drop(&mut self) {
        if self.kind.takes_cancel() {
            self.progress.cancel.cancel();
        }
        if let Some(thread) = self.thread.take() {
            // The panic hook reported a panic there, and one here could abort.
            thread.join().ok();
        }
        // A result `poll` took is not here any more: this is an export a quit waited for.
        if let Ok(JobResult::Exported(Err(error))) = self.landed.try_recv() {
            tracing::error!(
                target: "darkroom::document",
                "the export failed: {}", ErrorChain::new(&error)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Duration;

    use common::{TempDir, fs};
    use scenarium::Manifest;

    use crate::core::document::Document;
    use crate::core::io::document;
    use crate::core::io::document::file_job::{FileJobs, JobKind, JobResult, JobStatus};
    use crate::core::wake::internals::noop;

    #[test]
    fn a_status_names_the_file_the_job_is_at() {
        let line = |kind, done, count| JobStatus { kind, done, count }.to_string();
        assert_eq!(line(JobKind::Pack, 0, 0), "Packing\u{2026}");
        assert_eq!(line(JobKind::Pack, 11, 100), "Packing 12 of 100");
        assert_eq!(line(JobKind::Export, 0, 3), "Exporting 1 of 3");
        assert_eq!(line(JobKind::Export, 3, 3), "Exporting 3 of 3");
        assert_eq!(line(JobKind::Open, 1, 3), "Opening 2 of 3");
    }

    /// A job posts its result, then wakes the frame that takes it. A cancelled pack or open lands
    /// nothing, a cancel reaches the kind it names alone, and an export dropped as it runs is on disk
    /// when the drop returns.
    #[test]
    fn a_pack_and_an_open_are_cancelled_and_an_export_finishes() {
        let dir = TempDir::new("darkroom-file-job");
        let (post, wakes) = mpsc::channel();
        let mut jobs = FileJobs::new(Arc::new(move || {
            post.send(()).ok();
        }));
        let end = |jobs: &mut FileJobs| {
            loop {
                if let Some(landed) = jobs.poll() {
                    assert_eq!(jobs.status(), None);
                    return landed;
                }
                wakes.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        };
        let export = |jobs: &mut FileJobs, name: &str| {
            jobs.start_export(
                Document::default(),
                Manifest::default(),
                dir.join(name),
                BTreeSet::new(),
            );
        };

        jobs.start_pack(BTreeSet::new(), dir.join("root"));
        assert_eq!(jobs.status().unwrap().kind, JobKind::Pack);
        assert!(matches!(end(&mut jobs), JobResult::Packed(Ok(_))));
        assert!(jobs.poll().is_none(), "once");
        assert!(!jobs.cancel(JobKind::Pack), "none runs");

        jobs.start_pack(BTreeSet::new(), dir.join("root"));
        assert!(!jobs.cancel(JobKind::Open), "a pack runs");
        assert!(jobs.cancel(JobKind::Pack));
        assert!(!jobs.cancel(JobKind::Pack), "stopped already");
        assert!(matches!(end(&mut jobs), JobResult::Cancelled));

        export(&mut jobs, "a.darkroom");
        for kind in [JobKind::Pack, JobKind::Open] {
            assert!(!jobs.cancel(kind));
        }
        assert!(matches!(end(&mut jobs), JobResult::Exported(Ok(_))));
        let exported = dir.join("a.darkroom");
        assert!(fs::is_file(&exported));

        for cancelled in [false, true] {
            let decoded = document::decode(&exported).unwrap();
            jobs.start_open(exported.clone(), decoded);
            assert_eq!(jobs.status().unwrap().kind, JobKind::Open);
            assert!(!cancelled || jobs.cancel(JobKind::Open));
            match end(&mut jobs) {
                JobResult::Opened { path, loaded } if !cancelled => {
                    assert_eq!(path, exported);
                    loaded.unwrap();
                }
                JobResult::Cancelled if cancelled => {}
                other => panic!("{other:?}"),
            }
        }

        let mut jobs = FileJobs::new(noop());
        export(&mut jobs, "b.darkroom");
        drop(jobs);
        assert!(fs::is_file(dir.join("b.darkroom")));
    }
}
