//! The bridge between the editor's `RuntimeHost` and the background graph-evaluation `Worker`
//! (`scenarium::worker`). It owns the worker's tokio runtime and the worker handle, and shares the
//! [`WorkerOutbox`] the worker's callback posts into. The host loop
//! ([`App::update`](crate::gui::app::App)) drains it each frame and is woken from off-thread via
//! the [`Wake`] callback.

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
use crate::core::worker_outbox::{Drained, WorkerOutbox};

/// A node's lambda may hold the worker it runs on while it computes, so a second thread keeps the
/// event sources, the timers and the quit's patience going. A run waits for each blocking body
/// before the next, so one thread is the run's and the other an event source's. More would idle:
/// loops inside a node run on `common::par`'s pool.
const WORKER_THREADS: BgThreads = BgThreads {
    workers: 2,
    blocking_max: 2,
};

/// What a run is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RunAsk {
    /// Every sink, and these nodes, which are off for such a run by themselves.
    Sinks { also: Vec<ProgramId> },
    /// These program nodes, their outputs delivered.
    Nodes(Vec<ProgramId>),
    /// These nodes, to keep the previews current: a run the next edit takes back.
    Refresh(Vec<ProgramId>),
    /// The event loop, whose first run initializes its sources.
    EventLoop,
}

/// Every command here answers whether the worker took it. A send only fails once the worker task
/// is gone, and then no report will ever arrive, so a caller that assumed success would leave the
/// UI waiting forever.
pub(crate) struct WorkerBridge {
    worker: Worker,
    outbox: Arc<WorkerOutbox>,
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
    /// thread: it posts the result into `outbox` and wakes the host.
    pub(crate) fn new(wake: Wake, outbox: Arc<WorkerOutbox>, quit_patience: Duration) -> Self {
        let runtime = BgRuntime::new("darkroom-worker", WORKER_THREADS);
        let posted = Arc::clone(&outbox);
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
            outbox,
            runtime: Some(runtime),
            quit_patience,
        }
    }

    /// Install `compiled`, drop what the cache holds of `unshown`, so the run computes them again,
    /// and run `ask`, answered by `WorkerReport::Fence(fence)` once it is over. One worker commit: a
    /// live event loop is rebuilt once, by the run asked for. Refused: a post for each, which the
    /// worker can take apart, so it rebuilds the loop and ends a run at the install alone.
    pub(crate) fn run(
        &self,
        compiled: Arc<CompiledGraph>,
        unshown: Vec<ProgramId>,
        ask: RunAsk,
        fence: u64,
    ) -> Result<(), WorkerExited> {
        let evict = (!unshown.is_empty()).then_some(WorkerMessage::EvictCache {
            program_ids: unshown,
        });
        let (ask, also) = match ask {
            RunAsk::Sinks { also } => (
                WorkerMessage::RunSinks,
                (!also.is_empty()).then_some(WorkerMessage::RunNodes { program_ids: also }),
            ),
            RunAsk::Nodes(program_ids) => (WorkerMessage::RunNodes { program_ids }, None),
            RunAsk::Refresh(program_ids) => (WorkerMessage::RefreshNodes { program_ids }, None),
            RunAsk::EventLoop => (WorkerMessage::StartEventLoop, None),
        };
        self.worker.send_many(
            [WorkerMessage::Update { compiled }]
                .into_iter()
                .chain(evict)
                .chain([ask])
                .chain(also)
                .chain([WorkerMessage::Fence(fence)]),
        )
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

    pub(crate) fn stop_event_loop(&self) -> Result<(), WorkerExited> {
        self.worker.send(WorkerMessage::StopEventLoop)
    }

    /// Swap all the worker said since the last frame into the empty `into` ([`WorkerOutbox`]).
    ///
    /// # Panics
    ///
    /// With the worker's own panic, once it ended by one: no run in flight ends any more.
    pub(crate) fn drain(&mut self, into: &mut Drained) {
        self.outbox.drain(into);
        let ended = |report: &WorkerReport| matches!(report, WorkerReport::Ended);
        if into.reports.iter().any(ended) {
            self.resume_end();
        }
    }

    /// Panic with what ended the worker while the host still ran.
    pub(crate) fn resume_end(&mut self) -> ! {
        let runtime = self.runtime.as_ref().expect("the drop alone takes it");
        match runtime.block_on(self.worker.exit(self.quit_patience)) {
            Err(ExitError::Panicked(error)) => panic::resume_unwind(error.into_panic()),
            ended => panic!("the worker ended while the host still ran: {ended:?}"),
        }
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
            | WorkerReport::Evicted { .. }
            | WorkerReport::Activity(_)
            | WorkerReport::Progress { .. }
            | WorkerReport::Completed(_)
            | WorkerReport::Fence(_)
            | WorkerReport::Ended => None,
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
pub(crate) mod test_internals {
    use scenarium::internals::calls::Calls;
    use scenarium::internals::test_graph::TestGraph;
    use scenarium::{
        CompiledGraph, Compiler, ConstValue, DataType, Invocation, InvokeError, ProgramId,
        async_lambda,
    };
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::{Notify, mpsc};
    use tokio::time;

    /// A program whose run a test holds: `held` waits inside it until it is let go or cancelled,
    /// and `after`, a sink, reads it.
    pub(crate) struct HeldRun {
        pub(crate) compiled: Arc<CompiledGraph>,
        pub(crate) held: ProgramId,
        /// The runs of `after`.
        pub(crate) after: Calls,
        entered: mpsc::UnboundedReceiver<()>,
        let_go: Arc<Notify>,
    }

    impl HeldRun {
        pub(crate) fn new() -> Self {
            let let_go = Arc::new(Notify::new());
            let (enter, entered) = mpsc::unbounded_channel();
            let after = Calls::default();
            let mut graph = TestGraph::new();
            graph.add("held", |node| {
                let let_go = Arc::clone(&let_go);
                node.output(DataType::Int).lambda(async_lambda!(
                    move |Invocation { ctx, outputs, .. }| {
                        enter = enter.clone(),
                        let_go = Arc::clone(&let_go)
                    } => {
                        let cancel = ctx.cancel_flag();
                        enter.send(()).unwrap();
                        let let_go = let_go.notified();
                        tokio::pin!(let_go);
                        while time::timeout(Duration::from_millis(1), &mut let_go).await.is_err() {
                            if cancel.is_cancelled() {
                                return Err(InvokeError::Cancelled);
                            }
                        }
                        outputs[0] = ConstValue::Int(1).into();
                        Ok(())
                    }
                ))
            });
            graph.add("after", |node| {
                let after = after.clone();
                node.sink()
                    .input(DataType::Int)
                    .observes(move |_| after.bump())
            });
            graph.wire("held", "after");
            Self {
                compiled: Arc::new(Compiler::default().compile(&graph.graphs, &graph.library)),
                held: ProgramId::from(graph.id("held")),
                after,
                entered,
                let_go,
            }
        }

        /// Wait until the run is inside `held`.
        pub(crate) fn wait_entered(&mut self) {
            self.entered.blocking_recv().expect("the run starts");
        }

        /// Let `held` end by itself.
        pub(crate) fn release(&self) {
            self.let_go.notify_one();
        }
    }
}

#[cfg(test)]
mod tests;
