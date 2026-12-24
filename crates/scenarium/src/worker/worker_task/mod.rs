use std::convert::Infallible;
use std::fmt;
use std::future;
use std::mem;
use std::sync::Arc;

use tokio::task;

use crate::containers::unique;
use crate::exec::cache::runtime_cache::cache_eviction::CacheEviction;
use crate::exec::cache::runtime_cache::cache_flush_report::CacheFlushReport;
use crate::exec::engine::{ExecEngine, ExecuteRequest};
use crate::exec::report::exec_outcome::ExecOutcome;
use crate::exec::report::run_reporter::RunPhase;
use crate::exec::report::run_reporter::RunReporter;
use crate::identity::program_id::ProgramId;
use crate::runtime::node_step::StepSink;
use crate::worker::active_event_loop::ActiveEventLoop;
use crate::worker::activity::WorkerActivity;
use crate::worker::batch_intent::{BatchIntent, LoopCommand};
use crate::worker::error::WorkerError;
use crate::worker::mailbox::{Mailbox, Taken};
use crate::worker::protocol::WorkerReport;
use crate::worker::run_epoch::RunEpoch;
use crate::worker::run_summary::RunSummaryPublisher;

/// The event loop, as the host asked for it: on from a start until a stop, whatever a cancel does to
/// the run that initializes its sources.
#[derive(Debug, Default)]
enum EventLoop {
    #[default]
    Off,
    /// Asked for, but the run that initializes its sources has not ended well: it is in flight, or
    /// was cancelled or refused, and the next batch runs it again. Each repeat takes another
    /// cancel, so no cancel means no repeat.
    Owed,
    Running(ActiveEventLoop),
}

impl EventLoop {
    const fn is_on(&self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Resolves only with a running loop's panic, which it resumes on the caller.
    async fn failed(&mut self) -> Infallible {
        match self {
            Self::Running(active) => active.failed().await,
            Self::Off | Self::Owed => future::pending().await,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventLoopTransition {
    Preserve,
    Stop,
    Rebuild,
}

impl EventLoopTransition {
    const fn for_intent(intent: &BatchIntent, event_loop: &EventLoop) -> Self {
        match (&intent.loop_request, event_loop) {
            (Some(LoopCommand::Start), _) | (None, EventLoop::Owed) => Self::Rebuild,
            (Some(LoopCommand::Stop), _) => Self::Stop,
            (None, EventLoop::Running(_)) if intent.install.is_some() => Self::Rebuild,
            (None, EventLoop::Off | EventLoop::Running(_)) => Self::Preserve,
        }
    }
}

/// Which halves of a flush report reach the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlushReporting {
    /// A flush the host asked for, by node. Everything it did not write is the answer, a type
    /// that will never persist included, since the node goes on showing itself disk-backed.
    Requested,
    /// The sweep a newly attached store owes every already-resident value. Nobody named these
    /// nodes, so an unpersistable type is a standing fact about the library; only a write that
    /// broke is raised.
    Sweep,
}

/// Where the worker's reports go: the host's callback, called in place on the worker task, and for a
/// node's steps on the thread that reports them. Shared, as such a thread can outlive the task.
#[derive(Clone)]
pub(crate) struct ReportSink(Arc<dyn Fn(WorkerReport) + Send + Sync>);

impl ReportSink {
    pub(crate) fn new(callback: impl Fn(WorkerReport) + Send + Sync + 'static) -> Self {
        Self(Arc::new(callback))
    }

    fn publish(&self, report: WorkerReport) {
        (self.0)(report);
    }
}

impl fmt::Debug for ReportSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReportSink")
    }
}

#[derive(Debug)]
pub(crate) struct WorkerTask {
    mailbox: Arc<Mailbox>,
    reports: ReportSink,
    engine: ExecEngine,
    summary: RunSummaryPublisher,
    outcome: ExecOutcome,
    intent: BatchIntent,
    event_loop: EventLoop,
    epoch: RunEpoch,
}

/// A task that ends refuses every later post and says so, however it ends.
impl Drop for WorkerTask {
    fn drop(&mut self) {
        self.mailbox.close();
        self.reports.publish(WorkerReport::Ended);
    }
}

impl WorkerTask {
    pub(crate) fn new(mailbox: Arc<Mailbox>, reports: ReportSink) -> Self {
        let mut engine = ExecEngine::default();
        let steps = reports.clone();
        engine.set_step_sink(StepSink::new(move |program_id, step| {
            steps.publish(WorkerReport::Progress {
                program_id,
                phase: RunPhase::Working(step),
            });
        }));
        Self {
            mailbox,
            reports,
            engine,
            summary: RunSummaryPublisher::default(),
            outcome: ExecOutcome::default(),
            intent: BatchIntent::default(),
            event_loop: EventLoop::Off,
            epoch: RunEpoch::default(),
        }
    }

    pub(crate) async fn run(mut self) {
        while self.next_batch().await == Taken::Batch {
            self.apply_intent().await;
            self.epoch.advance();
            task::yield_now().await;
        }
        if self.end_event_loop().await {
            self.report_idle();
        }
    }

    /// Wait for the next batch, or the shutdown. An owed event loop is work already, so with one the
    /// batch comes without a wait, and may be empty.
    ///
    /// An event task's panic is resumed ahead of a post, which is ready at nearly every wake and
    /// would keep the panic waiting for good.
    async fn next_batch(&mut self) -> Taken {
        loop {
            let owed = matches!(self.event_loop, EventLoop::Owed);
            if !owed {
                tokio::select! {
                    biased;
                    never = self.event_loop.failed() => match never {},
                    () = self.mailbox.posted() => {}
                }
            }
            self.intent.clear();
            match self.mailbox.take_into(&mut self.intent) {
                Taken::Nothing if owed => return Taken::Batch,
                // A cancel voided the event that woke this take, and its source waits for the
                // epoch to move.
                Taken::Nothing => self.epoch.advance(),
                taken => return taken,
            }
        }
    }

    async fn apply_intent(&mut self) {
        let transition = EventLoopTransition::for_intent(&self.intent, &self.event_loop);
        let ended_loop = if transition == EventLoopTransition::Preserve {
            false
        } else {
            self.intent.void_events();
            self.end_event_loop().await
        };

        // The graph op leads: every stage below is about the program it establishes. After the
        // store, the store's sweep wrote the outgoing document's values into the incoming root; see
        // [`BatchIntent`].
        if mem::take(&mut self.intent.cleared) {
            self.engine.clear();
            self.reports.publish(WorkerReport::Cleared);
        }
        if let Some(compiled) = self.intent.install.take() {
            self.engine.install(Arc::clone(&compiled));
            // After the install: reconciling onto the new program releases the slots of the nodes
            // it dropped.
            let cache_ram_bytes = self.engine.resident_cache_ram();
            self.reports.publish(WorkerReport::Installed {
                compiled,
                cache_ram_bytes,
            });
        }

        if let Some(cache) = self.intent.disk_store.take() {
            self.engine.set_disk_store(cache);
        }
        let failures = self.engine.prune_store().await;
        if !failures.is_empty() {
            self.reports
                .publish(WorkerReport::Error(WorkerError::CachePrune { failures }));
        }
        if let Some(bytes) = self.intent.ram_headroom.take() {
            self.engine.set_ram_headroom(bytes);
        }

        self.evict_cache().await;
        self.flush_cache().await;

        // Rebuilding the loop re-initializes every event source, whether or not a message asked.
        if transition == EventLoopTransition::Rebuild {
            self.intent.seeds.event_sources = true;
            self.event_loop = EventLoop::Owed;
        }
        let refresh = self.intent.refresh.drain(..);
        unique::extend(&mut self.intent.seeds.program_ids, refresh);
        let runs = !self.intent.seeds.is_empty() && !self.engine.is_empty();
        if runs {
            self.execute(transition).await;
        } else if transition == EventLoopTransition::Rebuild {
            // An empty program has no source to run.
            self.event_loop = EventLoop::Off;
        }
        // `execute` reports the activity itself, so only a stop with no follow-up run is idle.
        if ended_loop && !runs {
            self.report_idle();
        }

        if let Some(fence) = self.intent.fence.take() {
            self.reports.publish(WorkerReport::Fence(fence));
        }
        #[cfg(test)]
        for reply in self.intent.syncs.drain(..) {
            reply.send(()).ok();
        }
    }

    async fn evict_cache(&mut self) {
        if self.intent.evict_cache.is_empty() {
            return;
        }

        // `engine` and `intent` are disjoint fields, so the ids drain straight into the engine.
        let CacheEviction { evicted, failures } = self
            .engine
            .evict_cache(self.intent.evict_cache.drain(..))
            .await;
        let cache_ram_bytes = self.engine.resident_cache_ram();
        self.reports.publish(WorkerReport::Evicted {
            program_ids: evicted,
            cache_ram_bytes,
        });
        if !failures.is_empty() {
            self.reports
                .publish(WorkerReport::Error(WorkerError::CacheEviction { failures }));
        }
    }

    /// Persist resident disk-backed values: the nodes this batch named, then, if it also asked for
    /// the sweep, every installed node.
    ///
    /// After the eviction, so a node named in both ends up with nothing on disk. The named half
    /// runs first: the sweep would otherwise reach those nodes as ordinary members and not report a
    /// type that will never persist.
    async fn flush_cache(&mut self) {
        if !self.intent.flush_cache.is_empty() {
            let report = self
                .engine
                .flush_cache(self.intent.flush_cache.drain(..))
                .await;
            self.report_flush(report, FlushReporting::Requested);
        }
        if mem::take(&mut self.intent.flush_all_caches) {
            let report = self.engine.flush_all_caches().await;
            self.report_flush(report, FlushReporting::Sweep);
        }
    }

    /// Raise whatever a flush left unwritten, under `reporting`'s policy; a flush that wrote
    /// everything reports nothing.
    fn report_flush(&self, report: CacheFlushReport, reporting: FlushReporting) {
        let CacheFlushReport {
            failures,
            unsupported,
        } = report;
        // The policy is the worker's: nothing correlates a report back to the host's command.
        let unsupported = match reporting {
            FlushReporting::Requested => unsupported,
            FlushReporting::Sweep => Vec::new(),
        };
        if failures.is_empty() && unsupported.is_empty() {
            return;
        }
        self.reports
            .publish(WorkerReport::Error(WorkerError::CacheFlush {
                failures,
                unsupported,
            }));
    }

    /// Run the batch's seeds, which stay in the batch so their buffers come back to the mailbox; a
    /// `Rebuild` starts the loop over the events the run armed, unless the run was cancelled or
    /// refused, which leaves the loop owed.
    async fn execute(&mut self, transition: EventLoopTransition) {
        if self.mailbox.shutting_down() {
            return;
        }
        let activity = self.executing_activity();
        self.reports.publish(WorkerReport::Activity(activity));
        let mut reporter = WorkerRunReporter {
            reports: &self.reports,
        };
        let result = self
            .engine
            .execute(
                ExecuteRequest {
                    seeds: &self.intent.seeds,
                    reporter: &mut reporter,
                    cancel: self.mailbox.cancel_token(),
                },
                &mut self.outcome,
            )
            .await;

        match result {
            Ok(()) => {
                let armed = mem::take(&mut self.outcome.armed_events);
                if transition == EventLoopTransition::Rebuild && !self.outcome.cancelled {
                    self.event_loop = if armed.is_empty() {
                        EventLoop::Off
                    } else {
                        let active = ActiveEventLoop::start(armed, &self.mailbox, &self.epoch);
                        EventLoop::Running(active)
                    };
                }
                let activity = self.resting_activity();
                self.reports.publish(WorkerReport::Completed(
                    self.summary.publish(activity, &mut self.outcome),
                ));
            }
            Err(error) => {
                let activity = self.resting_activity();
                self.reports.publish(WorkerReport::Activity(activity));
                self.reports
                    .publish(WorkerReport::Error(WorkerError::Exec { error }));
            }
        }
    }

    /// Turn the loop off and answer whether it was on. A running one is stopped, then what its tasks
    /// fired after this batch was taken is forgotten: none fires again once they are joined.
    async fn end_event_loop(&mut self) -> bool {
        match mem::take(&mut self.event_loop) {
            EventLoop::Off => false,
            EventLoop::Owed => true,
            EventLoop::Running(mut active) => {
                active.stop().await;
                self.mailbox.void_events();
                true
            }
        }
    }

    fn report_idle(&self) {
        self.reports
            .publish(WorkerReport::Activity(WorkerActivity::Idle));
    }

    const fn executing_activity(&self) -> WorkerActivity {
        if self.event_loop.is_on() {
            WorkerActivity::ExecutingEventLoop
        } else {
            WorkerActivity::Executing
        }
    }

    const fn resting_activity(&self) -> WorkerActivity {
        if self.event_loop.is_on() {
            WorkerActivity::EventLoop
        } else {
            WorkerActivity::Idle
        }
    }
}

/// Publishes a run's live feedback to the host by value, so the executor hands each event straight
/// over instead of queueing it for a relay.
#[derive(Debug)]
struct WorkerRunReporter<'a> {
    reports: &'a ReportSink,
}

impl RunReporter for WorkerRunReporter<'_> {
    fn progress(&mut self, program_id: ProgramId, phase: RunPhase) {
        self.reports
            .publish(WorkerReport::Progress { program_id, phase });
    }
}

#[cfg(test)]
mod tests;
