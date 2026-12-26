//! [`Worker`]: the handle a host drives a background worker task through.

use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time;

use crate::worker::error::{ExitError, WorkerExited};
use crate::worker::mailbox::Mailbox;
use crate::worker::protocol::{WorkerMessage, WorkerReport};
use crate::worker::worker_task::{ReportSink, WorkerTask};

pub(crate) mod active_event_loop;
pub(crate) mod activity;
pub(crate) mod batch_intent;
pub(crate) mod error;
mod mailbox;
pub(crate) mod protocol;
mod run_epoch;
pub(crate) mod run_summary;
mod worker_task;

/// A worker task, and the mailbox every message, cancel and shutdown reaches it through. Dropped,
/// it asks the task to end and aborts it.
#[derive(Debug)]
pub struct Worker {
    /// `None` once [`exit`](Self::exit) has seen it end or aborted it.
    task: Option<JoinHandle<()>>,
    mailbox: Arc<Mailbox>,
}

impl Worker {
    pub fn new(callback: impl Fn(WorkerReport) + Send + Sync + 'static) -> Self {
        let mailbox = Arc::new(Mailbox::default());
        let task = WorkerTask::new(Arc::clone(&mailbox), ReportSink::new(callback));
        Self {
            task: Some(tokio::spawn(task.run())),
            mailbox,
        }
    }

    /// Stop the run in flight and void every run posted before this call, whichever side of a batch
    /// take the cancel lands on.
    pub fn cancel(&self) {
        self.mailbox.cancel();
    }

    /// Void the refreshes posted so far, and stop the run in flight if it is a refresh alone. A run
    /// asked for goes on, and a refresh posted next waits behind it.
    pub fn cancel_refresh(&self) {
        self.mailbox.cancel_refresh();
    }

    pub fn send(&self, msg: WorkerMessage) -> Result<(), WorkerExited> {
        self.mailbox.post([msg])
    }

    pub fn send_many<T: IntoIterator<Item = WorkerMessage>>(
        &self,
        msgs: T,
    ) -> Result<(), WorkerExited> {
        self.mailbox.post(msgs)
    }

    /// Cancel the run in flight, stop the event loop, start no other run, do the evictions and
    /// flushes posted before, and wait for the task to end; past `patience`, abort it. Nothing
    /// stops a lambda that never returns, so the host names how long it waits, as tokio's
    /// `Runtime::shutdown_timeout` does
    /// ([`Runtime`](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html)). Dropped
    /// halfway, it leaves the task for the worker's drop to abort.
    pub async fn exit(&mut self, patience: Duration) -> Result<(), ExitError> {
        let Some(task) = &mut self.task else {
            return Ok(());
        };
        self.mailbox.shut_down();
        let ended = match time::timeout(patience, &mut *task).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => {
                assert!(error.is_panic(), "only `exit` and a drop abort the task");
                Err(ExitError::Panicked(error))
            }
            Err(_elapsed) => {
                task.abort();
                Err(ExitError::TimedOut)
            }
        };
        self.task = None;
        ended
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // The shutdown also cancels a lambda's work off the task, which an abort does not reach.
        self.mailbox.shut_down();
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests;
