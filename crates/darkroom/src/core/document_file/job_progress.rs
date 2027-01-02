//! [`JobProgress`]: how far a job of [`FileJobs`](crate::core::document_file::file_jobs::FileJobs)
//! came.

use std::fmt::{self, Formatter};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::CancelToken;

use crate::core::wake::Wake;

/// How far a job came, which its thread writes and the frame reads. The default is that of a save
/// on the frame, which nobody watches.
#[derive(Default)]
pub(crate) struct JobProgress {
    pub(crate) cancel: CancelToken,
    pub(super) done: AtomicUsize,
    pub(super) count: AtomicUsize,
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

    /// Of work nobody watches, which `cancel` stops.
    pub(crate) fn stopped_by(cancel: CancelToken) -> Self {
        Self {
            cancel,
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
