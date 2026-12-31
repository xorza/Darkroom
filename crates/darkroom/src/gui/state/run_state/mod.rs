//! Last graph run's runtime state: per-node execution outcomes and logs, plus the latest value each
//! preview node published. One [`RunState`] per [`App`], updated as worker reports arrive.
//!
//! **Two halves with different owners.** `nodes` and `previews` belong to the open document and die
//! with it ([`RunState::clear`]). `compiled`, `activity` and `cache_ram_bytes` describe the
//! *worker* and are written only by what it reports: an in-flight run still reports against the
//! program the worker acknowledged. A document swap asks the worker to drop its program and cache,
//! and the `Cleared` acknowledgement resets `compiled` and `cache_ram_bytes`; `activity` moves by
//! its own reports. Of the first half, `previews` is swept per node once a frame and `nodes` only
//! wholesale; see the `nodes` field.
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
//! - **A result shows only where the node that gave it still runs the same func.** Each row holds
//!   the func that ran, and a reader names the func the node runs now, so a node put in place of
//!   another under its id, or an instance in place of another, reads as not run, and an undo brings
//!   the result back. Refused: dropping rows on an edit, which loses them to an undo.
//! - **An instance shows the worst status inside it and the time summed**, and its footer names
//!   the node that failed ([`InstanceRunState`]), while the node that status came from still runs
//!   its func. Each report is folded into the instances above it when it lands, not read off the
//!   graph each frame.

pub(crate) mod run_outcome;

use std::collections::{BTreeMap, HashMap};
use std::mem;
use std::ops::Bound;
use std::sync::Arc;
use std::time::Instant;

use common::ErrorChain;
use palantir::Assets;
use scenarium::CompiledGraph;
use scenarium::DynamicValue;
use scenarium::LogLevel;
use scenarium::NodeExecStatus;
use scenarium::NodeStep;
use scenarium::RunError;
use scenarium::WorkerActivity;
use scenarium::{FuncId, InstancePath, Library, PortId, ProgramId};
use scenarium::{RunPhase, RunSummary};
use scenarium::{WorkerError, WorkerReport};

use crate::core::document::Document;
use crate::core::runtime_host::RuntimeHost;
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::core::view_tap;
use crate::core::wake::Wake;
use crate::core::worker_outbox::Drained;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::state::run_state::run_outcome::{RunNote, RunOutcome};

/// The row of `program_id` as a run of `compiled` writes it: a fresh one where none is, or where
/// the last one is of another func.
///
/// A report can only name a node of the compiled graph the worker acknowledged; a miss is a
/// protocol violation.
fn reported<'a>(
    nodes: &'a mut BTreeMap<ProgramId, NodeRunState>,
    compiled: &CompiledGraph,
    program_id: ProgramId,
) -> &'a mut NodeRunState {
    let func = compiled
        .func_id(program_id)
        .expect("a worker report names a node of the acknowledged compiled graph");
    let node = nodes
        .entry(program_id)
        .or_insert_with(|| NodeRunState::new(func));
    if node.func != func {
        *node = NodeRunState::new(func);
    }
    node
}

/// Whether `program_id` is a view tap of `compiled`, a node no person sees and no figure counts.
fn is_tap(compiled: &CompiledGraph, program_id: ProgramId) -> bool {
    compiled.func_id(program_id).is_some_and(view_tap::is_func)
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
    /// The input ports the run could not satisfy, including a port bound to a disabled or missing
    /// producer.
    MissingInputs(Vec<PortId>),
    /// The failure's message; `None` while only live progress has reported it.
    Errored(Option<String>),
    /// Never ran, as another node failed. Apart from `Errored` so only the node that failed reads
    /// as the cause.
    Skipped(SkipCause),
}

/// The node whose failure left another without a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkipCause {
    /// A node it reads from failed.
    Upstream,
    /// An identical node, whose result it would have taken, failed.
    Twin,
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
            Self::Skipped(_) => 5,
            Self::Errored(_) => 6,
        }
    }
}

/// Everything the editor knows about one node from the last run.
#[derive(Debug, PartialEq)]
pub(crate) struct NodeRunState {
    /// The func that ran: the result is of no other.
    func: FuncId,
    status: ExecStatus,
    logs: Vec<NodeLog>,
    /// RAM this node's cached output holds after the last run; zero unless it retains a value.
    ram_bytes: usize,
}

impl NodeRunState {
    const fn new(func: FuncId) -> Self {
        Self {
            func,
            status: ExecStatus::None,
            logs: Vec::new(),
            ram_bytes: 0,
        }
    }

    pub(crate) const fn logs(&self) -> &[NodeLog] {
        self.logs.as_slice()
    }

    pub(crate) const fn status(&self) -> &ExecStatus {
        &self.status
    }

    pub(crate) const fn ram_bytes(&self) -> usize {
        self.ram_bytes
    }
}

/// Where a fold's status came from: a node and the func it ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RanNode {
    program_id: ProgramId,
    func: FuncId,
}

/// What the nodes inside one instance came to in the last run: the status that asks most for a look
/// by [`ExecStatus::severity`], `Executed` carrying their total time and `Running` the earliest
/// start with its step, and the node it came from, the first of its kind in program order. As a
/// collapsed group's row sums its children in a profiler.
#[derive(Debug, PartialEq)]
pub(crate) struct InstanceRunState {
    status: ExecStatus,
    executed_secs: f64,
    from: RanNode,
}

impl InstanceRunState {
    /// What an instance came to whose first node with a row is `program_id`.
    fn new(program_id: ProgramId, node: &NodeRunState) -> Self {
        let mut instance = Self {
            status: ExecStatus::None,
            executed_secs: 0.0,
            from: RanNode {
                program_id,
                func: node.func,
            },
        };
        instance.absorb(program_id, node);
        instance
    }

    pub(crate) const fn status(&self) -> &ExecStatus {
        &self.status
    }

    /// The first node inside, in program order, the last run failed.
    pub(crate) const fn failed(&self) -> Option<ProgramId> {
        match self.status {
            ExecStatus::Errored(_) => Some(self.from.program_id),
            _ => None,
        }
    }

    /// Fold in `node`, the row of `program_id` inside this instance, which follows every node
    /// folded so far in program order.
    fn absorb(&mut self, program_id: ProgramId, node: &NodeRunState) {
        let status = &node.status;
        if let ExecStatus::Executed(secs) = status {
            self.executed_secs += secs;
        }
        let started_earlier = matches!(
            (&self.status, status),
            (ExecStatus::Running { since: open, .. }, ExecStatus::Running { since, .. })
                if since < open
        );
        if started_earlier || status.severity() > self.status.severity() {
            // An instance's missing inputs are its inner nodes', which name none of its own ports.
            self.status = match status {
                ExecStatus::MissingInputs(_) => ExecStatus::MissingInputs(Vec::new()),
                other => other.clone(),
            };
            self.from = RanNode {
                program_id,
                func: node.func,
            };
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
    /// 2. **Nothing reads a dead entry.** Every reader is a node widget, and one whose node runs
    ///    another func than the entry's reads none.
    /// 3. **The memory is small and bounded:** an enum, a short `Vec<NodeLog>` and two strings per
    ///    node, reset at the next completed run. The swept caches release textures as
    ///    large as the device takes.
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
    /// The runs asked for that are over, as [`RuntimeHost::runs_asked`] counts them.
    runs_over: u64,
    /// What the last sync drained, empty between two.
    drained: Drained,
    /// RAM held by the worker's runtime cache, as of the last report that measured it: a completed
    /// run, an eviction, or an install, the only measurement a program with nothing to run
    /// produces.
    cache_ram_bytes: usize,
}

#[derive(Debug)]
pub(crate) struct RunFeed<'a> {
    pub(crate) runtime: &'a mut RuntimeHost,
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
            runs_over: 0,
            drained: Drained::default(),
            cache_ram_bytes: 0,
        }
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

    pub(crate) const fn runs_over(&self) -> u64 {
        self.runs_over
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
    pub(crate) fn sync(&mut self, feed: RunFeed<'_>, assets: &mut Assets, document: &Document) {
        let RunFeed { runtime, status } = feed;
        let mut drained = mem::take(&mut self.drained);
        runtime.drain(&mut drained);
        self.apply_reports(drained.reports.drain(..), status);
        self.queue_published(drained.published.drain(), document);
        self.drained = drained;
        self.previews.land(assets);
        self.previews.reconcile(document);
    }

    /// Fold `reports` in order. A completed run reprojects per-node `ExecStatus` and logs; a failed
    /// run clears both and surfaces as a note.
    fn apply_reports(
        &mut self,
        reports: impl IntoIterator<Item = WorkerReport>,
        status: &mut StatusLog,
    ) {
        for report in reports {
            self.apply_report(report, status);
        }
        for path in self.stale_instances.drain(..) {
            let instance = path.instance().expect("a stale path names an instance");
            let parent = path.parent().expect("a stale path names an instance");
            // Ordered by program id, the nodes inside an instance follow its own id in one run.
            let mut inside = self
                .nodes
                .range((
                    Bound::Excluded(ProgramId::of(parent, instance)),
                    Bound::Unbounded,
                ))
                .take_while(|(id, _)| id.ids().starts_with(path.ids()));
            let (&first, node) = inside
                .next()
                .expect("a stale instance holds the node whose row made it stale");
            let mut folded = InstanceRunState::new(first, node);
            for (&program_id, node) in inside {
                folded.absorb(program_id, node);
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
                // Every report of the program that went came ahead of this one, so a failure that
                // stands is that program's.
                status.clear(StatusFamily::Cache);
                status.clear(StatusFamily::Run);
            }
            WorkerReport::Evicted {
                program_ids,
                cache_ram_bytes,
            } => self.apply_eviction(&program_ids, cache_ram_bytes),
            WorkerReport::Ended => unreachable!("the drain panics with what ended the worker"),
            WorkerReport::Error(error) => {
                let family = match &error {
                    WorkerError::Exec { .. } => {
                        self.clear();
                        StatusFamily::Run
                    }
                    WorkerError::CacheEviction { .. }
                    | WorkerError::CachePrune { .. }
                    | WorkerError::CacheFlush { .. } => StatusFamily::Cache,
                };
                status.park_error(family, ErrorChain::new(&error).to_string());
            }
            WorkerReport::Activity(activity) => self.activity = activity,
            WorkerReport::Fence(runs_over) => self.runs_over = runs_over,
            WorkerReport::Progress { program_id, phase } => self.apply_progress(program_id, phase),
            WorkerReport::Completed(summary) => {
                status.clear(StatusFamily::Run);
                let compiled = self
                    .compiled
                    .as_ref()
                    .expect("worker reported results before installing a compiled graph");
                if let Some(RunNote {
                    severity,
                    line,
                    cause,
                }) = RunOutcome::of(&summary, |program_id| !is_tap(compiled, program_id)).note()
                {
                    status.park_run(severity, line, cause);
                }
                self.activity = summary.activity;
                self.replace_results(&summary);
            }
        }
    }

    /// Everything the last run said of `id`, where it ran `func`.
    pub(crate) fn node(&self, id: ProgramId, func: FuncId) -> Option<&NodeRunState> {
        self.nodes.get(&id).filter(|node| node.func == func)
    }

    /// What the nodes inside `path` came to, while the node that status came from still runs the
    /// func it ran.
    pub(crate) fn instance(
        &self,
        document: &Document,
        library: &Library,
        path: InstancePath,
    ) -> Option<&InstanceRunState> {
        self.instances.get(&path).filter(|instance| {
            let RanNode { program_id, func } = instance.from;
            document.program_func(library, program_id) == Some(func)
        })
    }

    /// How program node `id` went, an instance as [`Self::instance`] says.
    pub(crate) fn status_of(
        &self,
        document: &Document,
        library: &Library,
        id: ProgramId,
    ) -> &ExecStatus {
        match document.program_func(library, id) {
            Some(func) => self.node(id, func).map(NodeRunState::status),
            None => self
                .instance(document, library, id.path().child(id.node_id()))
                .map(InstanceRunState::status),
        }
        .unwrap_or(&ExecStatus::None)
    }

    /// Live progress: overwrite the node's status with the newest one, so `Running` is replaced by
    /// the finish that follows. A step changes a running node alone: the work of a cancelled lambda
    /// can report one after its node, its run or its program ended.
    fn apply_progress(&mut self, program_id: ProgramId, phase: RunPhase) {
        let status = match phase {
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
        if is_tap(compiled, program_id) {
            return;
        }
        reported(&mut self.nodes, compiled, program_id).status = status;
        self.mark_instances_stale(program_id);
    }

    fn apply_step(&mut self, program_id: ProgramId, reported: NodeStep) {
        let installed = self
            .compiled
            .as_ref()
            .and_then(|compiled| compiled.func_id(program_id));
        if let Some(node) = self.nodes.get_mut(&program_id)
            && installed == Some(node.func)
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
                    .and_modify(|instance| instance.absorb(program_id, node))
                    .or_insert_with(|| InstanceRunState::new(program_id, node));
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
        for node in self.nodes.values_mut() {
            node.status = ExecStatus::None;
            node.logs.clear();
            node.ram_bytes = 0;
        }
        for node in &update.nodes {
            let silent = node.status.is_none() && node.ram_bytes == 0;
            if silent || is_tap(compiled, node.program_id) {
                continue;
            }
            let row = reported(&mut self.nodes, compiled, node.program_id);
            row.ram_bytes = node.ram_bytes;
            if let Some(status) = &node.status {
                row.status = match status {
                    NodeExecStatus::Cached => ExecStatus::Cached,
                    NodeExecStatus::Executed { elapsed_secs } => {
                        ExecStatus::Executed(*elapsed_secs)
                    }
                    NodeExecStatus::MissingInputs { ports } => {
                        ExecStatus::MissingInputs(ports.clone())
                    }
                    NodeExecStatus::Errored {
                        error: RunError::SkippedUpstream,
                    } => ExecStatus::Skipped(SkipCause::Upstream),
                    NodeExecStatus::Errored {
                        error: RunError::SkippedTwin,
                    } => ExecStatus::Skipped(SkipCause::Twin),
                    NodeExecStatus::Errored { error } => {
                        ExecStatus::Errored(Some(ErrorChain::new(error).to_string()))
                    }
                };
            }
        }
        for entry in &update.logs {
            reported(&mut self.nodes, compiled, entry.program_id)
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

    /// Drop what is shown of `evicted`, the nodes that hold nothing any more, the cache left at
    /// `cache_ram_bytes`.
    fn apply_eviction(&mut self, evicted: &[ProgramId], cache_ram_bytes: usize) {
        self.cache_ram_bytes = cache_ram_bytes;
        for program_id in evicted {
            if let Some(node) = self.nodes.get_mut(program_id) {
                node.ram_bytes = 0;
            }
            // With its cache evicted a preview cannot be re-derived without a run; one outside the
            // cone is still cached and stays on screen.
            self.previews.remove(*program_id);
            self.previews.remove(view_tap::tap(*program_id));
        }
        self.drop_empty_nodes();
    }

    /// Queue the conversion of each `published` value. One whose program id belongs to an earlier
    /// compile is dropped, as a preview only shows the current run's value.
    fn queue_published(
        &mut self,
        published: impl Iterator<Item = (ProgramId, DynamicValue)>,
        document: &Document,
    ) {
        // Each lands under its own node, so the order they come in changes nothing.
        for (program_id, value) in published {
            let Some(compiled) = &self.compiled else {
                continue;
            };
            if !compiled.contains(program_id) {
                continue;
            }
            let shown = if is_tap(compiled, program_id) {
                view_tap::tap(program_id)
            } else {
                program_id
            };
            // A node the document lost since the compile, or that no viewer shows any more, shows
            // nothing, so its value converts for none.
            if document.shows_value(shown) {
                let stretch = document.preview_stretch(shown);
                self.previews.publish(shown, value, stretch);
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
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::core::document::Document;
    use crate::core::status_log::StatusLog;
    use crate::gui::state::run_state::RunState;
    use scenarium::{
        CompiledGraph, Library, ProgramId, RunPhase, RunSummary, WorkerActivity, WorkerReport,
    };
    use std::sync::Arc;

    impl RunState {
        pub(crate) const fn set_activity(&mut self, activity: WorkerActivity) {
            self.activity = activity;
        }

        /// Take in the install of a program of exactly `nodes`, each running what it runs in
        /// `document`.
        pub(crate) fn install(
            &mut self,
            document: &Document,
            library: &Library,
            nodes: impl IntoIterator<Item = ProgramId>,
        ) {
            let nodes = nodes.into_iter().map(|id| {
                let func = document
                    .program_func(library, id)
                    .expect("a program holds nodes with a body alone");
                (id, func)
            });
            self.apply_report(
                WorkerReport::Installed {
                    compiled: Arc::new(CompiledGraph::bare(nodes)),
                    cache_ram_bytes: 0,
                },
                &mut StatusLog::default(),
            );
        }

        /// Take in `phase` as the worker's report on `node`, of a program of that node alone.
        pub(crate) fn progress(
            &mut self,
            document: &Document,
            library: &Library,
            node: ProgramId,
            phase: RunPhase,
        ) {
            self.install(document, library, [node]);
            self.apply_report(
                WorkerReport::Progress {
                    program_id: node,
                    phase,
                },
                &mut StatusLog::default(),
            );
        }

        /// Take in `summary` as the worker's completed run of a program of exactly its rows' nodes.
        pub(crate) fn complete(
            &mut self,
            document: &Document,
            library: &Library,
            summary: RunSummary,
            status: &mut StatusLog,
        ) {
            let nodes = summary.nodes.iter().map(|row| row.program_id);
            self.install(document, library, nodes);
            self.apply_report(WorkerReport::Completed(Arc::new(summary)), status);
        }
    }
}

#[cfg(test)]
mod tests;
