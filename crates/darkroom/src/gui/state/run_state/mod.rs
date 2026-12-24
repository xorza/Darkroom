//! Last graph run's runtime state: per-node execution outcomes and logs, plus the latest value each
//! preview node published. One [`RunState`] per [`App`], updated as worker reports arrive.
//!
//! **Two halves with different owners.** `nodes` and `previews` belong to the open document and die
//! with it ([`RunState::clear`]). `compiled`, `activity` and `cache_ram_bytes` describe the *worker* and
//! are written only by what it reports: an in-flight run still reports against the program the
//! worker acknowledged. A document swap asks the worker to drop its program and cache, and the
//! `Cleared` acknowledgement resets them. Of the first half, `previews` is swept per node once a
//! frame and `nodes` only wholesale; see the `nodes` field.
//!
//! Node statuses are keyed by program id, which every report names and the worker-confirmed
//! [`CompiledGraph`] holds; an id this install never emitted is a protocol violation, not a node to
//! skip. Each instance's state is folded from the nodes inside it, under the path of instances down
//! to it.
//!
//! A status is assigned, never folded: a **completed** summary clears the previous run before
//! writing, while live **progress** overwrites one node in place. Progress is a liveness cue and
//! the completed summary corrects it at the end.
//!
//! [`App`]: crate::gui::app::App
//!
//! # Decisions
//!
//! - **An instance shows the worst status inside it and the time summed**, and its footer names
//!   the node that failed ([`InstanceRunState`]). Each report is folded into the instances above
//!   it when it lands, not read off the graph each frame.

pub(crate) mod run_outcome;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::mem;
use std::ops::Bound;
use std::sync::Arc;
use std::time::Instant;

use palantir::Ui;

use crate::core::document::Document;
use crate::core::runtime_host::RuntimeHost;
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::core::wake::Wake;
use common::ErrorChain;
use scenarium::CompiledGraph;
use scenarium::DynamicValue;
use scenarium::LogLevel;
use scenarium::NodeExecStatus;
use scenarium::NodeStep;
use scenarium::RunError;
use scenarium::WorkerActivity;
use scenarium::{InstancePath, ProgramId};
use scenarium::{RunPhase, RunSummary};
use scenarium::{WorkerError, WorkerReport};

use crate::gui::state::preview_store::PreviewStore;
use crate::gui::state::run_state::run_outcome::RunOutcome;

/// A report row can only name a node of the compiled graph the worker acknowledged; a miss is a
/// protocol violation.
fn assert_reported(compiled: &CompiledGraph, program_id: ProgramId) {
    debug_assert!(
        compiled.contains(program_id),
        "worker report identity must belong to the acknowledged compiled graph"
    );
}

/// Per-node execution outcome of the last run, with its detail, so the two cannot disagree.
#[derive(Clone, PartialEq, Default, Debug)]
pub(crate) enum ExecStatus {
    #[default]
    None,
    Cached,
    /// Wall-clock run time in seconds.
    Executed(f64),
    /// Since the instant the node started, for live elapsed-so-far, and the last of its own steps
    /// it reported.
    Running {
        since: Instant,
        step: Option<NodeStep>,
    },
    /// The input ports the run could not satisfy, by index on the node, including a port bound
    /// to a disabled or missing producer.
    MissingInputs(Vec<usize>),
    /// The failure's message; `None` while only live progress has reported it.
    Errored(Option<String>),
    /// Never ran: a node before it failed. Apart from `Errored` so only the node that failed reads
    /// as the cause.
    Skipped,
}

impl ExecStatus {
    /// How much a status asks for a look, the most last.
    const fn severity(&self) -> u8 {
        match self {
            Self::None => 0,
            Self::Cached => 1,
            Self::Executed(_) => 2,
            Self::Running { .. } => 3,
            Self::MissingInputs(_) => 4,
            Self::Skipped => 5,
            Self::Errored(_) => 6,
        }
    }
}

/// Everything the editor knows about one node from the last run.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct NodeRunState {
    status: ExecStatus,
    logs: Vec<NodeLog>,
    /// RAM this node's cached output holds after the last run; zero unless it retains a value.
    ram_bytes: usize,
}

impl NodeRunState {
    pub(crate) const fn status(&self) -> &ExecStatus {
        &self.status
    }

    pub(crate) const fn ram_bytes(&self) -> usize {
        self.ram_bytes
    }
}

/// What the nodes inside one instance came to in the last run: the status that asks most for a look
/// by [`ExecStatus::severity`], `Executed` carrying their total time and `Running` the earliest
/// start with its step, and the first node that failed. As a collapsed group's row sums its children
/// in a profiler.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct InstanceRunState {
    status: ExecStatus,
    executed_secs: f64,
    failed: Option<ProgramId>,
}

impl InstanceRunState {
    pub(crate) const fn status(&self) -> &ExecStatus {
        &self.status
    }

    /// The first node inside, in program order, the last run failed.
    pub(crate) const fn failed(&self) -> Option<ProgramId> {
        self.failed
    }

    /// Fold in `node`, the status of `program_id` inside this instance, which follows every node
    /// folded so far in program order.
    fn absorb(&mut self, program_id: ProgramId, node: &ExecStatus) {
        if let ExecStatus::Executed(secs) = node {
            self.executed_secs += secs;
        }
        if let ExecStatus::Errored(_) = node
            && self.failed.is_none()
        {
            self.failed = Some(program_id);
        }
        match (&self.status, node) {
            (ExecStatus::Running { since: open, .. }, ExecStatus::Running { since, .. })
                if since < open =>
            {
                self.status = node.clone();
            }
            _ if node.severity() > self.status.severity() => {
                // An instance's missing inputs are its inner nodes', which name none of its own
                // ports.
                self.status = match node {
                    ExecStatus::MissingInputs(_) => ExecStatus::MissingInputs(Vec::new()),
                    other => other.clone(),
                };
            }
            _ => {}
        }
        if let ExecStatus::Executed(_) = self.status {
            self.status = ExecStatus::Executed(self.executed_secs);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NodeLog {
    pub(crate) level: LogLevel,
    pub(crate) message: String,
}

/// Runtime state for the current editor. Off the serialized state.
#[derive(Debug)]
pub(crate) struct RunState {
    /// What the last run said about each node: a **record of that run**, not a cache swept against
    /// the document, so deliberately absent from the `NodeId`-keyed caches the once-a-frame pass
    /// sweeps.
    ///
    /// 1. **Going stale on an edit is what these mean.** A status says what the last run said, not
    ///    what the graph would do now. Sweeping on delete would make delete-then-undo the one edit
    ///    that discards results.
    /// 2. **Nothing reads a dead entry.** Every reader is a node widget.
    /// 3. **The memory is small and bounded:** an enum, a short `Vec<NodeLog>` and two strings per
    ///    node, reset at the next completed run. The swept caches release textures up to 8192²
    ///    RGBA8.
    ///
    /// Ordered by program id, so the nodes inside one instance are one run of it.
    nodes: BTreeMap<ProgramId, NodeRunState>,
    /// What the nodes inside each instance came to, folded from `nodes` when a summary lands and,
    /// for instances above a progress row, once the frame's reports are in.
    instances: HashMap<InstancePath, InstanceRunState>,
    /// The instances above this frame's progress rows, each once: folded again by
    /// [`Self::apply_reports`] after the last report, so a frame of rows costs one fold per
    /// instance.
    stale_instances: Vec<InstancePath>,
    previews: PreviewStore,
    compiled: Option<Arc<CompiledGraph>>,
    activity: WorkerActivity,
    /// The runs the worker reported ended, completed or failed. Only grows, so a reader that noted
    /// it before asking for a run knows when one ended after. The worker merges one batch's run
    /// commands into one run, so this counts runs, not requests.
    runs_ended: u64,
    reports: VecDeque<WorkerReport>,
    /// RAM held by the worker's runtime cache, as of the last report that measured it: a completed
    /// run, or an install, the only measurement a program with nothing to run produces. Eviction
    /// clears it until the next run, as eviction has no reply.
    cache_ram_bytes: usize,
    published: HashMap<ProgramId, DynamicValue>,
    /// What the last completed run came to; `None` before one and after a [`Self::clear`].
    outcome: Option<RunOutcome>,
}

#[derive(Debug)]
pub(crate) struct RunFeed<'a> {
    pub(crate) runtime: &'a RuntimeHost,
    pub(crate) status: &'a mut StatusLog,
}

impl RunState {
    pub(crate) fn new(wake: Wake) -> Self {
        Self {
            nodes: BTreeMap::new(),
            instances: HashMap::new(),
            stale_instances: Vec::new(),
            previews: PreviewStore::new(wake),
            compiled: None,
            activity: WorkerActivity::default(),
            runs_ended: 0,
            reports: VecDeque::new(),
            cache_ram_bytes: 0,
            published: HashMap::new(),
            outcome: None,
        }
    }

    pub(crate) const fn outcome(&self) -> Option<RunOutcome> {
        self.outcome
    }

    pub(crate) const fn previews(&self) -> &PreviewStore {
        &self.previews
    }

    pub(crate) const fn previews_mut(&mut self) -> &mut PreviewStore {
        &mut self.previews
    }

    pub(crate) const fn activity(&self) -> WorkerActivity {
        self.activity
    }

    pub(crate) const fn runs_ended(&self) -> u64 {
        self.runs_ended
    }

    /// Whether a run asked for after [`Self::runs_ended`] read `runs_before` has ended, and none
    /// runs now. The count tells, not the activity alone: a run the worker has not taken yet reads
    /// as no run executing.
    pub(crate) const fn ended_since(&self, runs_before: u64) -> bool {
        self.runs_ended > runs_before && !self.activity.is_executing()
    }

    pub(crate) const fn cache_ram_bytes(&self) -> usize {
        self.cache_ram_bytes
    }

    /// Take in what the worker reported and the preview nodes published since the last frame, then
    /// the preview store's upkeep: land the conversions that finished and sweep what `document` no
    /// longer holds.
    ///
    /// The reports fold first, so `compiled` names the program a value taken with them is of; and a
    /// value queues before the landing, so a conversion of an older publish of the same node finds
    /// itself superseded.
    ///
    /// Runs from `App::sweep`, once a frame (every sweep is idempotent, while `record` runs *twice*
    /// on a frame carrying action input), before the session rebuilds its scene.
    pub(crate) fn sync(&mut self, feed: RunFeed<'_>, ui: &Ui, document: &Document) {
        let RunFeed { runtime, status } = feed;
        let mut reports = mem::take(&mut self.reports);
        self.runs_ended += runtime.drain(&mut reports, &mut self.published);
        self.apply_reports(&mut reports, status);
        self.reports = reports;
        self.queue_published(document);
        self.previews.land(ui);
        self.previews.reconcile(document);
    }

    /// Fold `reports` in order. A completed run reprojects per-node `ExecStatus` and logs; a failed
    /// run clears both and surfaces in the status bar.
    fn apply_reports(&mut self, reports: &mut VecDeque<WorkerReport>, status: &mut StatusLog) {
        while let Some(report) = reports.pop_front() {
            self.apply_report(report, status);
        }
        for path in self.stale_instances.drain(..) {
            let instance = path.instance().expect("a stale path names an instance");
            let parent = path.parent().expect("a stale path names an instance");
            let mut folded = InstanceRunState::default();
            // Ordered by program id, the nodes inside an instance follow its own id in one run.
            let inside = self
                .nodes
                .range((
                    Bound::Excluded(ProgramId::of(parent, instance)),
                    Bound::Unbounded,
                ))
                .take_while(|(id, _)| id.ids().starts_with(path.ids()));
            for (&program_id, node) in inside {
                folded.absorb(program_id, &node.status);
            }
            self.instances.insert(path, folded);
        }
    }

    fn apply_report(&mut self, report: WorkerReport, status: &mut StatusLog) {
        match report {
            WorkerReport::Installed {
                compiled,
                cache_ram_bytes,
            } => {
                self.compiled = Some(compiled);
                // An install releases what the dropped nodes held; its figure is measured
                // afterwards and is the only correction when the new program has nothing to run.
                self.cache_ram_bytes = cache_ram_bytes;
            }
            WorkerReport::Cleared => {
                self.compiled = None;
                self.cache_ram_bytes = 0;
                self.clear();
            }
            WorkerReport::Error(error) => {
                if matches!(&error, WorkerError::Exec { .. }) {
                    self.runs_ended += 1;
                    self.clear();
                }
                status.park_error(StatusFamily::Run, ErrorChain::new(&error).to_string());
            }
            WorkerReport::Activity(activity) => self.activity = activity,
            WorkerReport::Progress { program_id, phase } => self.apply_progress(program_id, phase),
            WorkerReport::Completed(summary) => {
                status.succeeded(StatusFamily::Run);
                self.activity = summary.activity;
                self.runs_ended += 1;
                self.replace_results(&summary);
            }
        }
    }

    pub(crate) fn exec_status(&self, id: ProgramId) -> &ExecStatus {
        self.node(id)
            .map_or(&ExecStatus::None, NodeRunState::status)
    }

    /// Everything the last run said about `id`, or `None`; one lookup for a reader that asks
    /// several things.
    pub(crate) fn node(&self, id: ProgramId) -> Option<&NodeRunState> {
        self.nodes.get(&id)
    }

    pub(crate) fn instance(&self, path: InstancePath) -> Option<&InstanceRunState> {
        self.instances.get(&path)
    }

    pub(crate) fn logs(&self, id: ProgramId) -> &[NodeLog] {
        self.nodes.get(&id).map_or(&[], |n| n.logs.as_slice())
    }

    /// Live progress: overwrite the node's status with the newest one, so `Running` is replaced by
    /// the finish that follows. A step changes a running node alone: the work of a cancelled lambda
    /// can report one after its node, its run or its program ended.
    fn apply_progress(&mut self, program_id: ProgramId, phase: RunPhase) {
        let reported = match phase {
            RunPhase::Working(step) => {
                self.apply_step(program_id, step);
                return;
            }
            RunPhase::Started { at } => ExecStatus::Running {
                since: at,
                step: None,
            },
            RunPhase::Succeeded { elapsed_secs } => ExecStatus::Executed(elapsed_secs),
            RunPhase::Failed { .. } => ExecStatus::Errored(None),
        };
        let compiled = self
            .compiled
            .as_ref()
            .expect("worker reported node progress before installing a compiled graph");
        assert_reported(compiled, program_id);
        self.nodes.entry(program_id).or_default().status = reported;
        self.mark_instances_stale(program_id);
    }

    fn apply_step(&mut self, program_id: ProgramId, reported: NodeStep) {
        let installed = self
            .compiled
            .as_ref()
            .is_some_and(|compiled| compiled.contains(program_id));
        if installed
            && let Some(node) = self.nodes.get_mut(&program_id)
            && let ExecStatus::Running { step, .. } = &mut node.status
        {
            *step = Some(reported);
            self.mark_instances_stale(program_id);
        }
    }

    fn mark_instances_stale(&mut self, program_id: ProgramId) {
        let mut path = program_id.path();
        while !path.is_main() {
            if !self.stale_instances.contains(&path) {
                self.stale_instances.push(path);
            }
            path = path
                .parent()
                .expect("a path past the main graph has a parent");
        }
    }

    fn fold_instances(&mut self) {
        self.instances.clear();
        self.stale_instances.clear();
        for (&program_id, node) in &self.nodes {
            let mut path = program_id.path();
            while !path.is_main() {
                self.instances
                    .entry(path)
                    .or_default()
                    .absorb(program_id, &node.status);
                path = path
                    .parent()
                    .expect("a path past the main graph has a parent");
            }
        }
    }

    fn replace_results(&mut self, update: &RunSummary) {
        let compiled = self
            .compiled
            .as_ref()
            .expect("worker reported results before installing a compiled graph");
        self.cache_ram_bytes = update.cache_ram_bytes;
        self.outcome = Some(RunOutcome::of(update));
        for node in self.nodes.values_mut() {
            node.status = ExecStatus::None;
            node.logs.clear();
            node.ram_bytes = 0;
        }
        for node in &update.nodes {
            assert_reported(compiled, node.program_id);
            let program_id = node.program_id;
            if let Some(status) = &node.status {
                let status = match status {
                    NodeExecStatus::Cached => ExecStatus::Cached,
                    NodeExecStatus::Executed { elapsed_secs } => {
                        ExecStatus::Executed(*elapsed_secs)
                    }
                    NodeExecStatus::MissingInputs { ports } => {
                        ExecStatus::MissingInputs(ports.clone())
                    }
                    NodeExecStatus::Errored {
                        error: RunError::SkippedUpstream,
                    } => ExecStatus::Skipped,
                    NodeExecStatus::Errored { error } => {
                        ExecStatus::Errored(Some(ErrorChain::new(error).to_string()))
                    }
                };
                self.nodes.entry(program_id).or_default().status = status;
            }
            if node.ram_bytes > 0 {
                self.nodes.entry(program_id).or_default().ram_bytes = node.ram_bytes;
            }
        }
        for entry in &update.logs {
            assert_reported(compiled, entry.program_id);
            self.nodes
                .entry(entry.program_id)
                .or_default()
                .logs
                .push(NodeLog {
                    level: entry.level,
                    message: entry.message.clone(),
                });
        }
        self.drop_empty_nodes();
        self.fold_instances();
    }

    /// Drop every node entry the last update left with nothing to show. The one definition of
    /// "empty": a node keeps its slot while it carries a status, a log line or retained RAM.
    fn drop_empty_nodes(&mut self) {
        self.nodes
            .retain(|_, n| n.status != ExecStatus::None || !n.logs.is_empty() || n.ram_bytes > 0);
    }

    /// Project an eviction of `evicted`, the nodes [`RuntimeHost::evict_cache`] resolved it to: the
    /// seed's whole downstream cone, not just the node the user clicked.
    ///
    /// Successful eviction has no reply, so this drops what the worker is about to drop, and the
    /// next completed run replaces it with measured truth. The global total cannot be projected: it
    /// deduplicates values shared between nodes by pointer, so subtracting per-node figures would
    /// over-count. It reads as unknown (the status bar drops the clause) until the next run.
    pub(crate) fn clear_cache_projections(&mut self, evicted: &[ProgramId]) {
        self.cache_ram_bytes = 0;
        for program_id in evicted {
            if let Some(node) = self.nodes.get_mut(program_id) {
                node.ram_bytes = 0;
            }
            // With its cache evicted a preview cannot be re-derived without a run; one outside the
            // cone is still cached and stays on screen.
            self.previews.remove(*program_id);
        }
        self.drop_empty_nodes();
    }

    /// Queue the conversion of each value taken in. One whose program id belongs to an earlier
    /// compile is dropped, as a preview only shows the current run's value.
    fn queue_published(&mut self, document: &Document) {
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each preview lands under its own node, so the order changes nothing"
        )]
        for (program_id, value) in self.published.drain() {
            // The borrow ends with the condition, so no clone of the compile is needed. A node the
            // document lost since the compile shows nothing, so its value converts for none.
            if self
                .compiled
                .as_ref()
                .is_some_and(|compiled| compiled.contains(program_id))
                && document.holds_preview_node(program_id)
            {
                let stretch = document.preview_stretch(program_id);
                self.previews.publish(program_id, value, stretch);
            }
        }
    }

    /// Drop the document-derived half: statuses, timings, logs and published values. The worker
    /// half is left alone; see the module doc.
    ///
    /// Called when a run failed or was cleared, and on a document swap (`App::adopt_document`).
    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
        self.instances.clear();
        self.stale_instances.clear();
        self.previews.clear();
        self.outcome = None;
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    #[cfg(test)]
    use scenarium::ProgramId;

    use crate::gui::state::run_state::RunState;
    #[cfg(test)]
    use std::sync::Arc;

    #[cfg(test)]
    use scenarium::{CompiledGraph, RunPhase, RunSummary, WorkerReport};

    #[cfg(test)]
    use crate::core::status_log::StatusLog;
    #[cfg(test)]
    use crate::gui::state::run_state::{ExecStatus, InstanceRunState, NodeRunState};

    #[cfg(test)]
    impl InstanceRunState {
        pub(crate) const fn executed_secs(&self) -> f64 {
            self.executed_secs
        }
    }

    impl RunState {
        #[cfg(test)]
        pub(crate) fn status(&self, id: ProgramId) -> ExecStatus {
            self.node(id)
                .map_or(ExecStatus::None, |node| node.status().clone())
        }

        #[cfg(test)]
        pub(crate) fn ram_bytes(&self, id: ProgramId) -> usize {
            self.node(id).map_or_default(NodeRunState::ram_bytes)
        }

        /// Take in `phase` as the worker's report on `node`, of a program of that node alone.
        #[cfg(test)]
        pub(crate) fn progress(&mut self, node: ProgramId, phase: RunPhase) {
            self.compiled = Some(Arc::new(CompiledGraph::bare([node])));
            self.apply_report(
                WorkerReport::Progress {
                    program_id: node,
                    phase,
                },
                &mut StatusLog::default(),
            );
        }

        /// Take in `summary` as the worker's completed run of a program of exactly its rows' nodes.
        #[cfg(test)]
        pub(crate) fn complete(&mut self, summary: RunSummary) {
            let nodes = summary.nodes.iter().map(|row| row.program_id);
            self.compiled = Some(Arc::new(CompiledGraph::bare(nodes)));
            self.apply_report(
                WorkerReport::Completed(Arc::new(summary)),
                &mut StatusLog::default(),
            );
        }
    }
}

#[cfg(test)]
mod tests;
