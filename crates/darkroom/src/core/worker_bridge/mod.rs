//! The bridge between the editor's `RuntimeHost` and the background graph-evaluation `Worker`
//! (`scenarium::worker`). It owns the worker's tokio runtime, the worker handle, and the
//! [`ReportMailbox`] the worker's callback posts results into. The host loop
//! ([`App::record`](crate::gui::app::App)) drains it each frame and is woken from off-thread via
//! the [`Wake`] callback.

use std::collections::VecDeque;
use std::fmt;
use std::fmt::Debug;
use std::fmt::Formatter;
use std::panic;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use common::{BgRuntime, BgThreads, ErrorChain};
use scenarium::CompiledGraph;
use scenarium::DiskStore;
use scenarium::ProgramId;
use scenarium::{ExitError, Worker, WorkerExited, WorkerMessage, WorkerReport};

use crate::core::status_log;
use crate::core::wake::Wake;
use crate::core::worker_bridge::report_mailbox::ReportMailbox;

pub(crate) mod report_mailbox;

/// A node's lambda may hold the worker it runs on while it computes, so a second thread keeps the
/// event sources, the timers and the quit's patience going. A run waits for each blocking body
/// before the next, so one thread is the run's and the other an event source's. More would idle:
/// loops inside a node run on `common::par`'s pool.
const WORKER_THREADS: BgThreads = BgThreads {
    workers: 2,
    blocking_max: 2,
};

/// Every command here answers whether the worker took it. A send only fails once the worker task
/// is gone, and then no report will ever arrive, so a caller that assumed success would leave the
/// UI waiting forever.
pub(crate) struct WorkerBridge {
    worker: Worker,
    reports: Arc<ReportMailbox>,
    /// Taken by the drop alone.
    runtime: Option<BgRuntime>,
    /// How long the drop waits for the running node once it is cancelled.
    quit_patience: Duration,
}

impl Debug for WorkerBridge {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkerBridge").finish_non_exhaustive()
    }
}

impl WorkerBridge {
    /// Spin up the worker on a fresh multi-thread runtime, memory-only until the host installs the
    /// disk-backed output cache via [`Self::set_disk_store`]. The callback runs on a worker
    /// thread: it posts the result into the mailbox and wakes the host.
    pub(crate) fn new(wake: Wake, quit_patience: Duration) -> Self {
        let runtime = BgRuntime::new("darkroom-worker", WORKER_THREADS);
        let reports = Arc::new(ReportMailbox::default());
        let posted = Arc::clone(&reports);
        // `Worker`'s `tokio::spawn` needs an ambient runtime.
        let worker = runtime.enter(|| {
            Worker::new(move |report| {
                if let Some(arrival) = Arrival::of(&report) {
                    arrival.log();
                }
                posted.post(report);
                (wake)();
            })
        });
        Self {
            worker,
            reports,
            runtime: Some(runtime),
            quit_patience,
        }
    }

    /// Install a compiled program. The worker acknowledges it with `WorkerReport::Installed`
    /// before processing reports from later commands.
    pub(crate) fn install(&self, compiled: Arc<CompiledGraph>) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::Update { compiled })
    }

    /// Install a program for a run and drop what the cache holds of `unshown`, so the run computes
    /// them again. It stops no event loop.
    pub(crate) fn install_for_run(
        &self,
        compiled: Arc<CompiledGraph>,
        unshown: Vec<ProgramId>,
    ) -> Result<(), WorkerExited> {
        self.install(compiled)?;
        if unshown.is_empty() {
            return Ok(());
        }
        self.worker.send(WorkerMessage::EvictCache {
            program_ids: unshown,
        })
    }

    /// Drop the installed program and everything its cache holds, and stop its event loop, acknowledged with
    /// `WorkerReport::Cleared`.
    pub(crate) fn clear(&self) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::Clear)
    }

    /// Install the current program and evict program nodes' cache cone as one worker commit.
    /// Stopping the event loop keeps it from repopulating the entries being removed.
    pub(crate) fn install_and_evict_cache(
        &self,
        compiled: Arc<CompiledGraph>,
        program_ids: Vec<ProgramId>,
    ) -> Result<(), WorkerExited> {
        self.worker.send_many([
            WorkerMessage::Update { compiled },
            WorkerMessage::EvictCache { program_ids },
            WorkerMessage::StopEventLoop,
        ])
    }

    /// Install the current program and persist program nodes' resident disk-backed values as one
    /// worker commit. The install has to lead: the engine reads each node's cache mode off the
    /// installed program, so a flush against the previous one would write nothing. No
    /// `StopEventLoop`, unlike the eviction: a flush leaves nothing for a loop to repopulate.
    pub(crate) fn install_and_flush_cache(
        &self,
        compiled: Arc<CompiledGraph>,
        program_ids: Vec<ProgramId>,
    ) -> Result<(), WorkerExited> {
        self.worker.send_many([
            WorkerMessage::Update { compiled },
            WorkerMessage::FlushCache { program_ids },
        ])
    }

    pub(crate) fn run_sinks(&self) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::RunSinks)
    }

    /// Execute these exact program nodes in the installed program and deliver their outputs.
    pub(crate) fn run_nodes(
        &self,
        program_ids: impl IntoIterator<Item = ProgramId>,
    ) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::RunNodes {
            program_ids: program_ids.into_iter().collect(),
        })
    }

    /// Execute these nodes to keep the previews current: a run the next edit takes back.
    pub(crate) fn refresh_nodes(&self, program_ids: Vec<ProgramId>) -> Result<(), WorkerExited> {
        self.worker
            .send(WorkerMessage::RefreshNodes { program_ids })
    }

    /// Point the engine's output cache at another store root. Attaching writes nothing; see
    /// [`Self::flush_all_caches`].
    pub(crate) fn set_disk_store(&self, cache: DiskStore) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::SetDiskStore(cache))
    }

    /// Keep `bytes` of memory free, dropping kept values past it during and after each run
    /// ([`WorkerMessage::SetRamHeadroom`]).
    pub(crate) fn set_ram_headroom(&self, bytes: u64) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::SetRamHeadroom(bytes))
    }

    /// Write every installed node's resident disk-backed value into the attached store, owed by
    /// values computed while there was nowhere to put them. The worker applies it after any
    /// `SetDiskStore` in the same batch.
    pub(crate) fn flush_all_caches(&self) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::FlushAllCaches)
    }

    /// Cancel the in-flight run and void every run requested before it. The running node
    /// finishes; no further nodes are scheduled.
    pub(crate) fn cancel_run(&self) {
        self.worker.cancel();
    }

    /// Void every refresh requested before it, and cancel the in-flight run if it is one.
    pub(crate) fn cancel_refresh(&self) {
        self.worker.cancel_refresh();
    }

    pub(crate) fn start_event_loop(&self) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::StartEventLoop)
    }

    pub(crate) fn stop_event_loop(&self) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::StopEventLoop)
    }

    /// Answer with [`WorkerReport::Fence`] once the runs asked for so far are over.
    pub(crate) fn fence(&self, fence: u64) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::Fence(fence))
    }

    /// Swap everything the worker posted since the last frame into the empty `reports`, merged
    /// ([`ReportMailbox`]).
    pub(crate) fn drain(&self, reports: &mut VecDeque<WorkerReport>) {
        self.reports.drain(reports);
    }
}

/// A worker that panicked takes the editor down with its own panic, as the release build aborts
/// on it anyway; resumed only when this thread is not already unwinding, which would abort.
///
/// A node still running when the patience ends is left behind: a runtime dropped the ordinary way
/// waits for every blocking body, with no limit.
impl Drop for WorkerBridge {
    fn drop(&mut self) {
        let runtime = self.runtime.take().expect("the drop alone takes it");
        match runtime.block_on(self.worker.exit(self.quit_patience)) {
            Ok(()) => {}
            Err(error @ ExitError::TimedOut) => {
                tracing::error!(
                    error = %ErrorChain::new(&error),
                    "quitting without the running node"
                );
                runtime.abandon();
            }
            Err(ExitError::Panicked(error)) if !thread::panicking() => {
                panic::resume_unwind(error.into_panic());
            }
            Err(error) => tracing::error!(
                error = %ErrorChain::new(&error),
                "worker task failed during shutdown"
            ),
        }
    }
}

/// What a report records in the log, logged as the worker posts it, so the log holds each run in
/// order and at the time it ran, also while a hidden window folds nothing.
#[derive(Debug, PartialEq, Eq)]
enum Arrival {
    /// A worker error, in the line the status log shows it with.
    Error(String),
    /// A run cancelled after `executed_node_count` nodes.
    Cancelled { executed_node_count: usize },
}

impl Arrival {
    fn of(report: &WorkerReport) -> Option<Self> {
        match report {
            WorkerReport::Error(error) => Some(Self::Error(ErrorChain::new(error).to_string())),
            WorkerReport::Completed(summary) if summary.cancelled => Some(Self::Cancelled {
                executed_node_count: summary.executed_node_count,
            }),
            WorkerReport::Installed { .. }
            | WorkerReport::Cleared
            | WorkerReport::Activity(_)
            | WorkerReport::Progress { .. }
            | WorkerReport::Completed(_)
            | WorkerReport::Fence(_) => None,
        }
    }

    fn log(&self) {
        match self {
            Self::Error(line) => status_log::log_error(line),
            Self::Cancelled {
                executed_node_count,
            } => tracing::info!("run cancelled after {executed_node_count} node(s)"),
        }
    }
}

#[cfg(test)]
mod tests;
