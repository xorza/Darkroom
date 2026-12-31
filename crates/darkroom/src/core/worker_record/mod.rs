//! What the worker said: how each node of the last run went, and what the worker does and holds. One
//! [`WorkerRecord`], of the [`RuntimeHost`] that sends it the runs.
//!
//! **A document that goes takes what is said of its nodes with it**, at once
//! ([`WorkerRecord::await_clear`]). The activity, the cache's size and the runs over are of the
//! *worker*, which may still be busy with a run of that document.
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
//! [`RuntimeHost`]: crate::core::runtime_host::RuntimeHost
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
pub(crate) mod run_view;

use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;
use std::sync::Arc;
use std::time::Instant;

use common::ErrorChain;
use scenarium::CompiledGraph;
use scenarium::LogLevel;
use scenarium::NodeDecl;
use scenarium::NodeExecStatus;
use scenarium::NodeStep;
use scenarium::RunError;
use scenarium::WorkerActivity;
use scenarium::{FuncId, InstancePath, Library, PortId, ProgramId};
use scenarium::{RunPhase, RunSummary};
use scenarium::{WorkerError, WorkerReport};

use crate::core::document::Document;
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::core::worker_record::run_outcome::{RunNote, RunOutcome};
use crate::core::worker_record::run_view::RunView;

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
#[derive(Debug, Default)]
pub(crate) struct WorkerRecord {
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
    /// [`Self::settle`] after the last report, so a frame of rows costs one fold per
    /// instance.
    stale_instances: Vec<InstancePath>,
    compiled: Option<Arc<CompiledGraph>>,
    activity: WorkerActivity,
    /// The clear whose answer is awaited. Until it comes, what the worker says of nodes is of the
    /// program that went, whose ids the next can hold too.
    awaited_clear: Option<u64>,
    /// The runs asked for that are over, as
    /// [`RuntimeHost::runs_asked`](crate::core::runtime_host::RuntimeHost::runs_asked) counts them.
    runs_over: u64,
    /// RAM held by the worker's runtime cache, as of the last report that measured it: a completed
    /// run, an eviction, or an install, the only measurement a program with nothing to run
    /// produces.
    cache_ram_bytes: usize,
}

impl WorkerRecord {
    pub(crate) const fn activity(&self) -> WorkerActivity {
        self.activity
    }

    pub(crate) const fn runs_over(&self) -> u64 {
        self.runs_over
    }

    pub(crate) const fn cache_ram_bytes(&self) -> usize {
        self.cache_ram_bytes
    }

    /// Fold again each instance above a progress row, once the reports of a sync are in.
    pub(crate) fn settle(&mut self) {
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

    /// Take `report` in. A completed run replaces each node's status and logs; a run that failed
    /// drops them and says so in a note. While a clear is awaited, what the worker says of itself
    /// counts alone.
    pub(crate) fn apply(&mut self, report: WorkerReport, status: &mut StatusLog) {
        let awaits_clear = self.awaited_clear.is_some();
        match report {
            WorkerReport::Progress { .. } | WorkerReport::Error(_) if awaits_clear => {}
            WorkerReport::Installed {
                compiled,
                cache_ram_bytes,
            } => {
                if !awaits_clear {
                    self.compiled = Some(compiled);
                }
                // An install releases what the dropped nodes held; its figure is measured
                // afterwards and is the only correction when the new program has nothing to run.
                self.cache_ram_bytes = cache_ram_bytes;
            }
            WorkerReport::Cleared(clear) => {
                self.cache_ram_bytes = 0;
                self.awaited_clear.take_if(|awaited| *awaited == clear);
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
                self.activity = summary.activity;
                self.cache_ram_bytes = summary.cache_ram_bytes;
                if awaits_clear {
                    return;
                }
                status.clear(StatusFamily::Run);
                if let Some(RunNote {
                    severity,
                    line,
                    cause,
                }) = RunOutcome::of(&summary).note()
                {
                    status.park_run(severity, line, cause);
                }
                self.replace_results(&summary);
            }
        }
    }

    /// How `id` went, where it still runs what `decl`, its declaration now, says. The caller has the
    /// declaration resolved, and each node drawn asks this in every pass.
    pub(crate) fn view(
        &self,
        document: &Document,
        library: &Library,
        id: ProgramId,
        decl: NodeDecl<'_>,
    ) -> RunView<'_> {
        match decl {
            NodeDecl::Func(func) => self
                .node(id, func.id())
                .map_or(RunView::None, RunView::Node),
            NodeDecl::Instance(_) => {
                let inside = id.path().child(id.node_id());
                self.instance(document, library, inside)
                    .map_or(RunView::None, RunView::Instance)
            }
            NodeDecl::Boundary { .. } => RunView::None,
        }
    }

    /// Everything the last run said of `id`, where it ran `func`.
    fn node(&self, id: ProgramId, func: FuncId) -> Option<&NodeRunState> {
        self.nodes.get(&id).filter(|node| node.func == func)
    }

    /// What the nodes inside `path` came to, while the node that status came from still runs the
    /// func it ran.
    fn instance(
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
        for node in self.nodes.values_mut() {
            node.status = ExecStatus::None;
            node.logs.clear();
            node.ram_bytes = 0;
        }
        for node in &update.nodes {
            if node.status.is_none() && node.ram_bytes == 0 {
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
        }
        self.drop_empty_nodes();
    }

    /// Another document takes the place of the one this is of: nothing of a node stands, and nothing
    /// more is taken in until `clear`, just sent, is answered.
    pub(crate) fn await_clear(&mut self, clear: u64) {
        self.awaited_clear = Some(clear);
        self.compiled = None;
        self.clear();
    }

    /// The program the rows are of, and each report until the next install: `None` before the first,
    /// and while a clear is awaited.
    pub(crate) fn compiled(&self) -> Option<&CompiledGraph> {
        self.compiled.as_deref()
    }

    fn clear(&mut self) {
        self.nodes.clear();
        self.instances.clear();
        self.stale_instances.clear();
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::core::document::Document;
    use crate::core::status_log::StatusLog;
    use crate::core::worker_record::WorkerRecord;
    use scenarium::{
        CompiledGraph, Library, ProgramId, RunPhase, RunSummary, WorkerActivity, WorkerReport,
    };
    use std::sync::Arc;

    impl WorkerRecord {
        /// Take `reports` in as one sync does.
        pub(crate) fn take_in(
            &mut self,
            reports: impl IntoIterator<Item = WorkerReport>,
            status: &mut StatusLog,
        ) {
            for report in reports {
                self.apply(report, status);
            }
            self.settle();
        }

        /// Whether it holds a row of `id`, whatever func that ran.
        pub(crate) fn has_row(&self, id: ProgramId) -> bool {
            self.nodes.contains_key(&id)
        }

        pub(crate) const fn set_activity(&mut self, activity: WorkerActivity) {
            self.activity = activity;
        }

        /// Take in the install of a program of exactly `nodes`, each running what it runs in
        /// `document`. A worker beside the record may still owe the answer to a clear, and says it
        /// before it installs the next program, so none is awaited past it.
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
            self.awaited_clear = None;
            self.take_in(
                [WorkerReport::Installed {
                    compiled: Arc::new(CompiledGraph::bare(nodes)),
                    cache_ram_bytes: 0,
                }],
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
            self.take_in(
                [WorkerReport::Progress {
                    program_id: node,
                    phase,
                }],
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
            self.take_in([WorkerReport::Completed(Box::new(summary))], status);
        }
    }
}

#[cfg(test)]
mod tests;
