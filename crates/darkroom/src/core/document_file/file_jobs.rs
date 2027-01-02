//! [`FileJobs`]: a pack, an export or the unpack of an archive that opens, whose files are read,
//! hashed and written off the frame.
//!
//! - **One job at a time**, so its progress is one line and two jobs do not fight over one disk. A
//!   pack or an export asked for while one runs is refused with a note. An open
//!   is what the person turns to next: it stops a pack or an open, waits for an export, and a later
//!   one takes its place. Refused: a queue of more than one, whose earlier entries nobody would
//!   see.
//! - **Only the files' bytes leave the frame.** A pack takes the paths to copy and hands back where
//!   each copy lies; the edit is read off the document as it stands then. An export takes a
//!   document of its own. An open takes the text the frame decoded and hands back the document,
//!   which the frame reconciles with its library.
//! - **A quit cancels a pack or an open and waits for an export**: either left half done changed
//!   nothing, and an export is the file the person asked for. The window waits with it, so a
//!   failure is seen. Refused: closing at once, which leaves a failure to the log alone; asking
//!   whether to stop the export, a question for a wait of seconds.

use std::collections::BTreeSet;
use std::fmt::{self, Display, Formatter};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::ErrorChain;
use scenarium::Manifest;

use crate::core::document::Document;
use crate::core::document_file::error::{DocumentLoadError, DocumentSaveError};
use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::resources::pack::{self, PackError, Packed};
use crate::core::document_file::{self, DecodedFile, LoadedFile, SaveReport};
use crate::core::off_frame::OffFrame;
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
    Packed(Result<Packed, PackError>),
    Exported(Result<SaveReport, DocumentSaveError>),
    Opened {
        ask: OpenAsk,
        loaded: Result<Box<LoadedFile>, DocumentLoadError>,
    },
}

/// What an open was asked with, which its job carries to where the document lands and does not
/// read.
#[derive(Debug)]
pub(crate) struct OpenAsk {
    pub(crate) remember: Remember,
    /// The open document's content revision as this was asked. Its unsaved edits up to there were
    /// given up; one made since is asked about.
    pub(crate) content_revision: u64,
    /// Whether the open turns the unsaved-changes prompt off, once it goes through.
    pub(crate) dont_ask_again: bool,
}

/// What the preferences remember of a file once it is the open document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Remember {
    /// The document the next launch reopens, and the first of the recent ones.
    AsLast,
    /// The first of the recent ones alone: a file the command line named leaves the last document
    /// as it was, until a save of it.
    AsRecent,
}

/// What the top bar says of a job: `Packing 12 of 100`, the file it is at, and `Packing…` until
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

/// The open that starts once the running job ends; a later one takes its place.
#[derive(Debug)]
struct NextOpen {
    ask: OpenAsk,
    decoded: DecodedFile,
}

/// The job that runs, if one does, and the open behind it.
pub(crate) struct FileJobs {
    running: Option<FileJob>,
    next: Option<NextOpen>,
    wake: Wake,
}

impl fmt::Debug for FileJobs {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileJobs")
            .field("running", &self.running)
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}

impl FileJobs {
    pub(crate) const fn new(wake: Wake) -> Self {
        Self {
            running: None,
            next: None,
            wake,
        }
    }

    /// The open that waits, ahead of the job it waits for.
    pub(crate) fn status(&self) -> Option<JobStatus> {
        if self.next.is_some() {
            return Some(JobStatus {
                kind: JobKind::Open,
                done: 0,
                count: 0,
            });
        }
        self.running.as_ref().map(|job| JobStatus {
            kind: job.kind,
            done: job.progress.done.load(Ordering::Relaxed),
            count: job.progress.count.load(Ordering::Relaxed),
        })
    }

    pub(crate) fn is_exporting(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|job| job.kind == JobKind::Export)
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
            JobResult::Exported(document_file::save_bundling(
                &document, &manifest, &path, &bundled, progress,
            ))
        });
    }

    /// Unpack what the archive read as `decoded` still holds, and load its document for `ask`, once
    /// the job that runs has ended: a pack or an open is stopped for it and lands nothing.
    pub(crate) fn open(&mut self, ask: OpenAsk, decoded: DecodedFile) {
        if self.running.is_none() {
            self.start_open(ask, decoded);
        } else {
            self.cancel_running();
            self.next = Some(NextOpen { ask, decoded });
        }
    }

    fn start_open(&mut self, ask: OpenAsk, decoded: DecodedFile) {
        self.start(JobKind::Open, move |progress| {
            let loaded = decoded.into_loaded(progress).map(Box::new);
            JobResult::Opened { ask, loaded }
        });
    }

    fn start(
        &mut self,
        kind: JobKind,
        body: impl FnOnce(&JobProgress) -> JobResult + Send + 'static,
    ) {
        assert!(self.running.is_none(), "one job runs at a time");
        let progress = Arc::new(JobProgress::watched(Arc::clone(&self.wake)));
        let result = OffFrame::spawn("resource-job", Arc::clone(&self.wake), {
            let progress = Arc::clone(&progress);
            move || body(&progress)
        });
        self.running = Some(FileJob {
            kind,
            progress,
            result,
        });
    }

    /// Stop the job of `kind` that runs, which then changes nothing, or the open that waits.
    /// Whether there was one that nothing had stopped yet.
    ///
    /// # Panics
    /// On a kind that takes no cancel.
    pub(crate) fn cancel(&mut self, kind: JobKind) -> bool {
        assert!(kind.takes_cancel(), "{kind:?} takes no cancel");
        let waited = kind == JobKind::Open && self.next.take().is_some();
        let ran = self
            .running
            .as_ref()
            .is_some_and(|job| job.kind == kind && job.stop());
        waited || ran
    }

    /// Stop the job that runs, if its kind takes a cancel, and drop the open that waits.
    pub(crate) fn cancel_running(&mut self) {
        self.next = None;
        if let Some(job) = &self.running
            && job.kind.takes_cancel()
        {
            job.stop();
        }
    }

    /// The result of the job that ended, once, and the open that waited for it starts. One stopped
    /// for that open has none.
    pub(crate) fn poll(&mut self) -> Option<JobResult> {
        let job = self.running.as_ref()?;
        let result = job.result.poll()?;
        let cancelled = job.progress.cancel.is_cancelled();
        self.running = None;
        if let Some(NextOpen { ask, decoded }) = self.next.take() {
            self.start_open(ask, decoded);
            if cancelled {
                return None;
            }
        }
        Some(if cancelled {
            JobResult::Cancelled
        } else {
            result
        })
    }
}

/// A job on its thread. Dropped, a pack and an open are cancelled and an export left to finish, and
/// the drop waits for what it did.
#[derive(Debug)]
struct FileJob {
    kind: JobKind,
    progress: Arc<JobProgress>,
    result: OffFrame<JobResult>,
}

impl FileJob {
    /// Tell the job to stop. Whether nothing had before.
    fn stop(&self) -> bool {
        let running = !self.progress.cancel.is_cancelled();
        self.progress.cancel.cancel();
        running
    }
}

impl Drop for FileJob {
    fn drop(&mut self) {
        if self.kind.takes_cancel() {
            self.stop();
        }
        // A result `poll` took is not here any more: this is an export of an app dropped without a
        // quit, which waits for one. A panic
        // is not resumed: the panic hook reported it on its thread, and one here could abort.
        if let Some(Ok(JobResult::Exported(Err(error)))) = self.result.wait() {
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
    use crate::core::document_file;
    use crate::core::document_file::file_jobs::{
        FileJobs, JobKind, JobResult, JobStatus, OpenAsk, Remember,
    };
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

        let ask = || OpenAsk {
            remember: Remember::AsLast,
            content_revision: 0,
            dont_ask_again: false,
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
            let decoded = document_file::decode(&exported).unwrap();
            jobs.open(ask(), decoded);
            assert_eq!(jobs.status().unwrap().kind, JobKind::Open);
            assert!(!cancelled || jobs.cancel(JobKind::Open));
            match end(&mut jobs) {
                JobResult::Opened { loaded, .. } if !cancelled => {
                    assert_eq!(loaded.unwrap().on_disk.path, exported);
                }
                JobResult::Cancelled if cancelled => {}
                other => panic!("{other:?}"),
            }
        }

        // An open stops the pack or open that runs, and a later one takes its place; behind an
        // export it waits, and a cancel of it leaves the export.
        let open = |jobs: &mut FileJobs, name: &str| {
            let path = dir.join(name);
            fs::copy(&exported, &path).unwrap();
            jobs.open(ask(), document_file::decode(&path).unwrap());
            let status = jobs.status().unwrap();
            assert_eq!(status.to_string(), "Opening\u{2026}");
        };
        jobs.start_pack(BTreeSet::new(), dir.join("root"));
        open(&mut jobs, "first.darkroom");
        open(&mut jobs, "second.darkroom");
        assert!(!jobs.is_exporting());
        let JobResult::Opened { loaded, .. } = end(&mut jobs) else {
            panic!("the pack and the first open land nothing");
        };
        assert_eq!(loaded.unwrap().on_disk.path, dir.join("second.darkroom"));
        for cancels in [false, true] {
            export(&mut jobs, "c.darkroom");
            open(&mut jobs, "first.darkroom");
            assert!(jobs.is_exporting());
            if cancels {
                assert!(jobs.cancel(JobKind::Open));
                assert!(!jobs.cancel(JobKind::Open), "stopped already");
            }
            loop {
                match jobs.poll() {
                    Some(JobResult::Exported(Ok(_))) => break,
                    None => wakes.recv_timeout(Duration::from_secs(10)).unwrap(),
                    other => panic!("{other:?}"),
                }
            }
            assert_eq!(jobs.status().is_none(), cancels);
            if !cancels {
                assert!(matches!(end(&mut jobs), JobResult::Opened { .. }));
            }
        }

        let mut jobs = FileJobs::new(noop());
        export(&mut jobs, "b.darkroom");
        drop(jobs);
        assert!(fs::is_file(dir.join("b.darkroom")));
    }
}
