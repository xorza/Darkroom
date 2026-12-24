//! The run loop and its transient state. The `Executor` owns the shared `ctx_manager`, the invoke
//! scratch, and each node's cross-run lambda state; the cross-run output cache lives in the
//! [`RuntimeCache`]. [`Executor::run`] invokes each scheduled node's lambda and gathers one
//! [`NodeOutcome`] per node.
//!
//! **Pre-run resolution.** The loop reads a schedule
//! [`resolve::sweep`](crate::exec::resolve::sweep) has already swept, so its dispositions, demand
//! and reader counts are authoritative for the whole run. A cut node, whose cone feeds only cache
//! hits, gets [`NodeOutcome::Cut`], so a disk-cached node's stale upstream isn't recomputed on
//! reopen. The one verdict the loop improves is a `Run` whose key is [`Stamp::Deferred`] because a
//! Bind-delivered path value exists only once its producers settle: the loop prepares that
//! identity off-thread, re-stamps at reach time, and serves the cache on a hit.

use std::fmt;
use std::time::Instant;

use tokio::task;

use common::{CancelToken, ErrorChain, SystemMemory};

use crate::containers::col::{Col, Idx};
use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::data::dynamic_value::DynamicValue;
use crate::data::path_form::PathForm;
use crate::decl::func::error::InvokeError;
use crate::decl::func::func_lambda::{Invocation, OutputDemand};
use crate::exec::idx::{NodeIdx, OutputAddr, OutputIdx};
use crate::exec::program_event::ProgramEvent;
use crate::exec::report::armed_event::ArmedEvent;
use crate::exec::report::exec_outcome::ExecOutcome;
use crate::exec::report::node_status::{NodeExecStatus, NodeStatus};
use crate::exec::report::run_reporter::{RunPhase, RunReporter};
use crate::runtime::ctx_manager::CtxManager;
use crate::runtime::log_entry::LogLevel;
use crate::runtime::node_step::StepSink;

use crate::exec::cache::disk_store::StorePolicy;
use crate::exec::cache::disk_store::error::StoreResult;
use crate::exec::cache::runtime_cache::{Restamp, ReuseOutcome, RuntimeCache};
use crate::exec::cache::runtime_slot::{OutputRead, Stamp};
use crate::exec::cache::stamp_job::error::StampError;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::error::RunError;
use crate::exec::executor::node_runtime::NodeRuntime;
use crate::exec::schedule::{Delivery, NodeState, RunSchedule};

mod node_runtime;

/// What became of a node this run, in one enum so run-time facts can't contradict (a `Reused`
/// node carries no run time).
#[derive(Debug, Default)]
enum NodeOutcome {
    /// Not reached this run: skipped for missing inputs, below a cancel, or unscheduled.
    #[default]
    Pending,
    /// Served from a RAM or disk cache under an unchanged digest.
    Reused,
    /// Pruned by the pre-run cut: every consumer that would read this node reused a cache.
    /// `cached` is whether its output remains resident; unprobed disk blobs are not.
    Cut { cached: bool },
    /// Its lambda ran and succeeded, taking `secs`.
    Ran { secs: f64 },
    /// Its lambda ran but errored: an invoke failure, or a cancel mid-invoke.
    Failed { error: RunError },
    /// Never ran: an upstream dependency errored, its func has no implementation, or the cached
    /// output it was to reuse failed to load.
    Skipped { error: RunError },
}

impl NodeOutcome {
    const fn error(&self) -> Option<&RunError> {
        match self {
            Self::Failed { error, .. } | Self::Skipped { error } => Some(error),
            _ => None,
        }
    }
}

#[derive(Default, Debug)]
pub(crate) struct Executor {
    ctx_manager: CtxManager,
    /// The values one turn hands over, empty between turns so none outlives the turn that read it.
    scratch: Vec<DynamicValue>,
    /// The run's mutable copy of the resolved reader counts; demand stays as the sweep left it.
    remaining_reads: RemainingOutputReads,
    /// Drained into the rows by [`collect_outcome`](Self::collect_outcome).
    outcomes: Col<NodeIdx, NodeOutcome>,
    /// Aligned to the installed program by [`reconcile`](Self::reconcile).
    pub(super) nodes: Col<NodeIdx, NodeRuntime>,
}

/// Everything one run borrows from the engine. `'r` is the reporter's own lifetime, as in
/// [`ExecFrame`].
#[derive(Debug)]
pub(crate) struct RunRequest<'a, 'r> {
    pub(crate) program: &'a CompiledGraph,
    /// Planned against `program` and resolved by [`ExecEngine::execute`](crate::exec::engine).
    pub(crate) schedule: &'a RunSchedule,
    pub(crate) cache: &'a mut RuntimeCache,
    pub(crate) reporter: &'a mut (dyn RunReporter + 'r),
    pub(crate) cancel: CancelToken,
    /// The run's count, stamped on each node it runs or serves so memory pressure drops the least
    /// recently used first.
    pub(crate) run: u64,
    /// The memory the process keeps free for everything else; zero keeps every value.
    pub(crate) ram_headroom: u64,
    /// Where the memory the process can still allocate is read.
    pub(crate) memory: MemoryProbe,
}

/// Reads the memory the process can still allocate: the system's, or a test's fixed figure.
#[derive(Clone, Copy)]
pub(crate) struct MemoryProbe(pub(crate) fn() -> u64);

impl Default for MemoryProbe {
    fn default() -> Self {
        Self(SystemMemory::available)
    }
}

impl fmt::Debug for MemoryProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MemoryProbe")
    }
}

/// How much the values a run makes may grow, as a share of the headroom, between two memory
/// readings: an eighth, often enough to stay near the headroom while a schedule of small values
/// seldom pays for a reading, tens of microseconds each.
const PRESSURE_CHECKS_PER_HEADROOM: u64 = 8;

/// What [`Executor::collect_outcome`] reduces a run against: the program and schedule the loop
/// walked, and the RAM each node holds once the engine released what the run left dead.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CollectRequest<'a> {
    pub(crate) program: &'a CompiledGraph,
    pub(crate) schedule: &'a RunSchedule,
    pub(crate) node_ram: &'a Col<NodeIdx, usize>,
}

#[derive(Default, Debug)]
struct RemainingOutputReads {
    counts: Col<OutputIdx, u32>,
}

impl RemainingOutputReads {
    fn seed(&mut self, schedule: &RunSchedule) {
        self.counts.clone_from(&schedule.outputs.readers);
    }

    fn is_last(&self, output_idx: OutputIdx) -> bool {
        self.counts[output_idx] == 1
    }

    fn consume(&mut self, output_idx: OutputIdx) -> bool {
        let remaining = &mut self.counts[output_idx];
        debug_assert!(
            *remaining > 0,
            "read an output more often than the resolved run counted"
        );
        *remaining = remaining.wrapping_sub(1);
        *remaining == 0
    }

    fn node_drained(&self, program: &CompiledGraph, node_idx: NodeIdx) -> bool {
        self.counts[program[node_idx].outputs]
            .iter()
            .all(|remaining| *remaining == 0)
    }
}

impl Executor {
    /// Moves the nodes' lambda state onto a newly installed program
    /// ([`CompiledGraph::realign`]), dropping that of a node whose implementation changed.
    pub(crate) fn reconcile(&mut self, prev: &CompiledGraph, program: &CompiledGraph) {
        program.realign(
            prev,
            &mut self.nodes,
            |node_idx, mut node| {
                node.reown(program[node_idx].func_ref);
                node
            },
            |node_idx| NodeRuntime::new(program[node_idx].func_ref),
        );
    }

    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
    }

    pub(crate) fn set_step_sink(&mut self, sink: StepSink) {
        self.ctx_manager.step_sink = Some(sink);
    }

    /// Walks `schedule.process_order`, giving each node one turn ([`ExecFrame::run_node`]).
    pub(crate) async fn run(&mut self, request: RunRequest<'_, '_>, outcome: &mut ExecOutcome) {
        let RunRequest {
            program,
            schedule,
            cache,
            reporter,
            cancel,
            run,
            ram_headroom,
            memory,
        } = request;

        outcome.clear();
        // Lets lambdas poll the cancel flag inside off-thread work.
        self.ctx_manager.cancel = cancel;
        self.ctx_manager.logs.clear();
        self.outcomes
            .reset_with(program.e_nodes.len(), NodeOutcome::default);
        self.remaining_reads.seed(schedule);

        {
            let mut frame = ExecFrame {
                program,
                schedule,
                cache,
                remaining_reads: &mut self.remaining_reads,
                scratch: &mut self.scratch,
                node_outcomes: &mut self.outcomes,
                nodes: &mut self.nodes,
                ctx: &mut self.ctx_manager,
                reporter,
                outcome,
            };

            let mut grown = 0_u64;
            for (process_idx, &node_idx) in schedule.process_order.iter().enumerate() {
                let serves = matches!(
                    schedule.states[node_idx],
                    NodeState::Run | NodeState::Reuse | NodeState::Twin { .. }
                );
                // A schedule of sync-completing lambdas never suspends on its own and would starve
                // everything sharing its thread. A node that serves nothing takes no time to
                // starve anything with. Not tokio's `consume_budget`, which yields only once the
                // task's budget is spent, so a lambda running for seconds would get no yield.
                if serves {
                    task::yield_now().await;
                }

                if frame.ctx.cancel.is_cancelled() {
                    frame.retire_cancelled_tail(process_idx);
                    break;
                }
                // A turn's RAM growth is what its slot holds after beyond before: a resident
                // reuse and a cut add nothing, a run, a twin or a blob load their values.
                let held_before = if ram_headroom > 0 {
                    frame.held_bytes(node_idx)
                } else {
                    0
                };
                frame.run_node(node_idx).await;
                if serves {
                    frame.cache.slot_mut(node_idx).mark_used(run);
                }
                if ram_headroom > 0 {
                    grown += frame.held_bytes(node_idx).saturating_sub(held_before);
                    if grown >= ram_headroom / PRESSURE_CHECKS_PER_HEADROOM {
                        grown = 0;
                        frame.relieve(ram_headroom, memory);
                    }
                }
            }
            // Once more at the end, as the next run starts from what this one kept.
            if ram_headroom > 0 {
                frame.relieve(ram_headroom, memory);
            }
        }

        self.ctx_manager.cur_program_id = None;
        outcome.logs.append(&mut self.ctx_manager.logs);
        outcome.cancelled = self.ctx_manager.cancel.is_cancelled();
        self.ctx_manager.cancel = CancelToken::never();
    }

    /// Reduces this run's per-node column and the RAM it left resident into one [`NodeStatus`]
    /// row per node. A node has no row when it neither produced a result nor holds a value.
    ///
    /// Separate from [`run`](Self::run) because `node_ram` can only be measured once the engine
    /// has released what the run left dead. It walks the program rather than `process_order`, as
    /// an unscheduled node can still hold RAM from an earlier run.
    pub(crate) fn collect_outcome(
        &mut self,
        request: CollectRequest<'_>,
        outcome: &mut ExecOutcome,
    ) {
        let CollectRequest {
            program,
            schedule,
            node_ram,
        } = request;
        for (idx, node_outcome) in self.outcomes.drain().enumerate() {
            let node_idx = NodeIdx::from_idx(idx);
            let status = match node_outcome {
                NodeOutcome::Reused | NodeOutcome::Cut { cached: true } => {
                    Some(NodeExecStatus::Cached)
                }
                NodeOutcome::Ran { secs } => {
                    outcome.executed_node_count += 1;
                    Some(NodeExecStatus::Executed { elapsed_secs: secs })
                }
                // A cancelled node has neither a run nor a failure of its own.
                NodeOutcome::Failed {
                    error: RunError::Cancelled,
                }
                | NodeOutcome::Cut { cached: false } => None,
                // A genuine failure did run, so it counts as executed.
                NodeOutcome::Failed { error } => {
                    outcome.executed_node_count += 1;
                    Some(NodeExecStatus::Errored { error })
                }
                NodeOutcome::Skipped { error } => Some(NodeExecStatus::Errored { error }),
                // The planner may have stopped here for want of an input, a verdict the run loop
                // can't give for a node it never reached.
                NodeOutcome::Pending => missing_inputs(program, schedule, node_idx),
            };
            let ram_bytes = node_ram[node_idx];
            if status.is_none() && ram_bytes == 0 {
                continue;
            }
            outcome.nodes.push(NodeStatus {
                program_id: program.program_ids[node_idx],
                status,
                ram_bytes,
            });
        }
    }
}

/// The unsatisfied input ports of a node the planner verdicted `MissingInputs`, else `None`.
///
/// Recomputed rather than stored, so only the rare missing node pays for it.
fn missing_inputs(
    program: &CompiledGraph,
    schedule: &RunSchedule,
    node_idx: NodeIdx,
) -> Option<NodeExecStatus> {
    if !schedule.states[node_idx].missing_required_inputs() {
        return None;
    }
    let ports: Vec<usize> = program.inputs[program[node_idx].inputs]
        .iter()
        .enumerate()
        .filter(|(_, input)| schedule.input_missing(input))
        .map(|(port_idx, _)| port_idx)
        .collect();
    debug_assert!(
        !ports.is_empty(),
        "a node verdicted `MissingInputs` has at least one unsatisfied port"
    );
    Some(NodeExecStatus::MissingInputs { ports })
}

/// One run's live state: the read-only schedule, the cache and scratch it mutates, and the sinks
/// it reports through. Bundled so the disjoint-field borrows are expressed once.
///
/// `'r` is the reporter's own lifetime, kept separate from `'a`: a `&mut dyn Trait` is invariant,
/// so sharing one lifetime would extend every borrow here to the caller's.
#[derive(Debug)]
struct ExecFrame<'a, 'r> {
    program: &'a CompiledGraph,
    schedule: &'a RunSchedule,
    cache: &'a mut RuntimeCache,
    remaining_reads: &'a mut RemainingOutputReads,
    scratch: &'a mut Vec<DynamicValue>,
    node_outcomes: &'a mut Col<NodeIdx, NodeOutcome>,
    nodes: &'a mut Col<NodeIdx, NodeRuntime>,
    ctx: &'a mut CtxManager,
    reporter: &'a mut (dyn RunReporter + 'r),
    outcome: &'a mut ExecOutcome,
}

impl ExecFrame<'_, '_> {
    /// The CPU bytes `node_idx`'s slot holds now.
    fn held_bytes(&mut self, node_idx: NodeIdx) -> u64 {
        u64::try_from(self.cache.held_ram(node_idx)).expect("a size fits in u64")
    }

    /// Reads the memory the process can still allocate and, while it is under `ram_headroom`,
    /// drops values no later step of this run serves or reads ([`RuntimeCache::relieve`]), as
    /// ComfyUI's default cache polls its headroom between nodes
    /// ([startup flags](https://docs.comfy.org/development/comfyui-server/startup-flags)).
    ///
    /// A value goes by its node's place in the run, not by its readers alone, as a root has none.
    /// A node not reached yet keeps it where the run will serve from it: a `Reuse`, or a `Run`
    /// with no digest yet, which a restamp may serve. Any other may lose it. A node already
    /// reached keeps it while a later reader is owed it.
    fn relieve(&mut self, ram_headroom: u64, memory: MemoryProbe) {
        let deficit = ram_headroom.saturating_sub((memory.0)());
        if deficit == 0 {
            return;
        }
        let (program, schedule) = (self.program, self.schedule);
        let (outcomes, reads) = (&*self.node_outcomes, &*self.remaining_reads);
        self.cache.relieve(program, deficit, |node_idx, slot| {
            match outcomes[node_idx] {
                NodeOutcome::Pending => match schedule.states[node_idx] {
                    NodeState::Reuse => false,
                    NodeState::Run => slot.stamp() != Stamp::Deferred,
                    _ => true,
                },
                _ => reads.node_drained(program, node_idx),
            }
        });
    }

    /// One node's turn. The resolved disposition decides what happens and is authoritative: a
    /// [`NodeState::Reuse`] is never re-derived here, as its producers may be pruned (see
    /// [`resolve::sweep`](crate::exec::resolve::sweep)).
    async fn run_node(&mut self, node_idx: NodeIdx) {
        let e_node = &self.program[node_idx];
        let demand = &self.schedule.outputs.demand[e_node.outputs];
        match self.schedule.states[node_idx] {
            // `process_order` and the state are written by the same arm, so an unsettled
            // scheduled node is a broken plan.
            NodeState::Unvisited => unreachable!("a scheduled node has a settled state"),
            // Excluded by the planner: the outcome stays `Pending`.
            NodeState::Disabled | NodeState::MissingInputs => {}
            // Every consumer that would read this node reused a cache. Report only a resident
            // value.
            NodeState::Cut => {
                self.node_outcomes[node_idx] = NodeOutcome::Cut {
                    cached: self.cache.is_resident_cur(node_idx),
                };
            }
            NodeState::Reuse => self.serve_reuse(node_idx, demand).await,
            NodeState::Twin { .. } => self.serve_twin(node_idx, demand).await,
            // Reuse is settled before `invoke_node`'s errored-dependency check: a digest-valid
            // cached value stays valid when an upstream re-ran for another consumer and failed.
            NodeState::Run => {
                if self.needs_invoke(node_idx, demand).await {
                    self.invoke_node(node_idx, demand).await;
                }
            }
        }
    }

    /// Coarse cancel: stops scheduling nodes and retires the tail's reads. A node mid-invoke
    /// isn't interrupted; unreached outcomes stay `Pending`.
    fn retire_cancelled_tail(&mut self, from_process_idx: usize) {
        let schedule = self.schedule;
        for &node_idx in &schedule.process_order[from_process_idx..] {
            match schedule.states[node_idx] {
                NodeState::Run => self.abandon_input_reads(node_idx),
                NodeState::Twin { .. } => self.abandon_twin_reads(node_idx),
                _ => {}
            }
        }
    }

    /// Serves a resolved reuse. The sweep only probed a disk hit, so the decode happens here at the
    /// node's own turn, ahead of every consumer.
    ///
    /// A blob that stopped loading since the probe cannot fall back to running, as the cut already
    /// pruned this node's producers, so it fails the node and its consumers skip as
    /// errored-upstream.
    async fn serve_reuse(&mut self, node_idx: NodeIdx, demand: &[OutputDemand]) {
        let program = self.program;
        let hydrated = self.cache.hydrate_reuse(program, node_idx, demand).await;
        match hydrated {
            ReuseOutcome::Missed => {
                self.mark_skipped(node_idx, RunError::CacheLoadFailed);
            }
            ReuseOutcome::Served => {
                self.node_outcomes[node_idx] = NodeOutcome::Reused;
                self.settle_blob_debt(node_idx).await;
                self.release_drained_outputs(node_idx);
            }
        }
    }

    /// Serves a twin: takes each output it demands from its leader ([`RunSchedule::twin_of`]) as
    /// a consumer reads a wire, so the leader's values release on the same last-read bookkeeping.
    /// A leader that failed leaves the twin skipped as errored upstream.
    ///
    /// Reported as served from cache, as the twin ran nothing. A twin whose own mode saves to disk
    /// owes its blob as a computed value does.
    async fn serve_twin(&mut self, node_idx: NodeIdx, demand: &[OutputDemand]) {
        let program = self.program;
        let leader = self
            .schedule
            .twin_of(node_idx)
            .expect("a twin names its leader");
        let failed = self.node_outcomes[leader].error().is_some();
        let output_ports = program[node_idx].outputs.offsets();
        debug_assert!(self.scratch.is_empty(), "a turn leaves the scratch empty");
        for port_idx in output_ports {
            if demand[port_idx as usize].is_skip() {
                self.scratch.push(DynamicValue::Unbound);
                continue;
            }
            let address = OutputAddr {
                node_idx: leader,
                port_idx,
            };
            if failed {
                self.complete_planned_read(address);
                continue;
            }
            let value = self.read_planned(address);
            self.scratch.push(value);
        }
        if failed {
            self.scratch.clear();
            self.mark_skipped(node_idx, RunError::SkippedUpstream);
            return;
        }
        let slot = self.cache.slot_mut(node_idx);
        for ((out, value), demand) in slot
            .invoke_outputs(demand)
            .iter_mut()
            .zip(self.scratch.drain(..))
            .zip(demand)
        {
            if !demand.is_skip() {
                *out = value;
            }
        }
        slot.stamp_produced();
        self.node_outcomes[node_idx] = NodeOutcome::Reused;
        self.store(node_idx, StorePolicy::PreserveCovering).await;
        self.release_drained_outputs(node_idx);
    }

    /// Whether this node's lambda still has to run, after the late second chance at reuse.
    ///
    /// A `Run` whose key is [`Stamp::Deferred`] because it folds a path the sweep could not
    /// identify, or a Bind-delivered path value it could not read yet (`hash_bound_fs_path`), is
    /// re-stamped now, as its producers have settled, and served from cache on a hit. An unkeyed
    /// node, of an impure cone, is not stamped again.
    ///
    /// `true`: nothing was improvable, the new digest still missed, the node is an event source,
    /// which always runs, or a declared path would not stamp, in which case the node runs uncached
    /// with a warning against its name. `false`: the turn is settled, served from cache or stopped
    /// by a cancel, which leaves the node as one never reached.
    ///
    /// Loading before retiring this node's input reads lets a failed load fall through to a
    /// normal invoke, unlike [`serve_reuse`](Self::serve_reuse).
    async fn needs_invoke(&mut self, node_idx: NodeIdx, demand: &[OutputDemand]) -> bool {
        if self.cache[node_idx].stamp() != Stamp::Deferred {
            return true;
        }
        let program = self.program;
        let restamped = self
            .cache
            .restamp(Restamp {
                program,
                schedule: self.schedule,
                node_idx,
                cancel: self.ctx.cancel.clone(),
            })
            .await;
        match restamped {
            Ok(()) => {}
            // Invoking would begin work the cancel exists to stop. The value an earlier run left
            // stays: its key is still not known.
            Err(StampError::Cancelled) => {
                self.abandon_input_reads(node_idx);
                return false;
            }
            // A path that would not read denies this node a cache key, not the ability to run: its
            // digest stays `None`, so it runs uncached. Only the lambda knows what the path was
            // for. This arm must not stay quiet, or a node that asked to be cached and never is
            // goes unseen.
            Err(error) => {
                self.ctx.log_node(
                    program.program_ids[node_idx],
                    LogLevel::Warn,
                    format!(
                        "running uncached, a declared path could not be identified: {}",
                        ErrorChain::new(&error)
                    ),
                );
                return true;
            }
        }
        // As the sweep's verdict: its events are armed by its lambda. Its value is stored under
        // the key it now has.
        if self.schedule.root_flags(node_idx).is_event_source() {
            return true;
        }
        match self.cache.hydrate_reuse(program, node_idx, demand).await {
            ReuseOutcome::Missed => true,
            ReuseOutcome::Served => {
                // It came in as `Run`, so the sweep counted it as a reader of each producer;
                // handing those reads back frees a value once its last real reader is gone. A
                // `Reuse` node never owned them.
                self.abandon_input_reads(node_idx);
                self.node_outcomes[node_idx] = NodeOutcome::Reused;
                self.settle_blob_debt(node_idx).await;
                self.release_drained_outputs(node_idx);
                false
            }
        }
    }

    /// Invokes the node's lambda and records the result, persisting a success to disk right away
    /// so a long run's earlier caches survive a later failure or cancel.
    async fn invoke_node(&mut self, node_idx: NodeIdx, demand: &[OutputDemand]) {
        let program = self.program;
        let e_node = &program[node_idx];
        let program_id = program.program_ids[node_idx];

        if self.has_errored_dependency(node_idx) {
            self.abandon_input_reads(node_idx);
            self.mark_skipped(node_idx, RunError::SkippedUpstream);
            return;
        }

        // Releases each producer whose last read this satisfies.
        self.collect_inputs(node_idx);

        debug_assert!(matches!(self.node_outcomes[node_idx], NodeOutcome::Pending));

        // Read by `CtxManager::log` to attribute logs.
        self.ctx.cur_program_id = Some(program_id);
        let invoke_start = Instant::now();
        self.reporter
            .progress(program_id, RunPhase::Started { at: invoke_start });

        let result = if let Some(refusal) = self.refused_input(node_idx) {
            Err(refusal)
        } else {
            let node = &mut self.nodes[node_idx];
            e_node
                .lambda
                .invoke(Invocation {
                    ctx: self.ctx,
                    state: &mut node.state,
                    event_state: &node.event_state,
                    inputs: self.scratch,
                    demand,
                    outputs: self.cache.slot_mut(node_idx).invoke_outputs(demand),
                })
                .await
                .map_err(|e| match e {
                    InvokeError::Cancelled => RunError::Cancelled,
                    InvokeError::InvalidInput {
                        idx,
                        expected,
                        actual,
                    } => RunError::InvalidInput {
                        input: program.input_name(node_idx, idx).to_owned(),
                        expected,
                        actual,
                    },
                    external @ InvokeError::External(_) => RunError::Invoke(external),
                })
        };
        let run_time = invoke_start.elapsed().as_secs_f64();
        // The lambda never reads its inputs again, so each value goes now.
        self.scratch.clear();

        // A cancellable lambda reports a cancel itself. Safety net for one that doesn't poll the
        // token (a builtin, a single decode): its `Ok` comes from an aborted run, so map it to
        // `Cancelled` and don't cache it. A genuine error stands, even mid-cancel.
        let result = match result {
            Ok(()) if self.ctx.cancel.is_cancelled() => Err(RunError::Cancelled),
            Ok(()) => {
                let slot = &self.cache[node_idx];
                let unbound = slot.unbound_demanded_outputs(demand);
                if unbound.is_empty() {
                    let types = &self.program.output_types[self.program[node_idx].outputs];
                    match slot.mistyped_outputs(types) {
                        outputs if outputs.is_empty() => Ok(()),
                        outputs => Err(RunError::OutputType { outputs }),
                    }
                } else {
                    Err(RunError::OutputsNotProduced { outputs: unbound })
                }
            }
            other => other,
        };
        let cancelled = matches!(&result, Err(RunError::Cancelled));
        let slot = self.cache.slot_mut(node_idx);
        let succeeded = match result {
            // The fresh output matches the node's current digest, so the next reuse check is a RAM
            // hit.
            Ok(()) => {
                slot.stamp_produced();
                self.node_outcomes[node_idx] = NodeOutcome::Ran { secs: run_time };
                true
            }
            Err(error) => {
                slot.clear_output();
                self.node_outcomes[node_idx] = NodeOutcome::Failed { error };
                false
            }
        };
        // A cancelled node reports no finish.
        if !cancelled {
            let phase = if succeeded {
                RunPhase::Succeeded {
                    elapsed_secs: run_time,
                }
            } else {
                RunPhase::Failed {
                    elapsed_secs: run_time,
                }
            };
            self.reporter.progress(program_id, phase);
        }
        if !succeeded {
            return;
        }

        let policy = if self.schedule.root_flags(node_idx).is_event_source() {
            self.collect_armed_events(node_idx);
            // It ran whatever its cache held, so a blob of more outputs may be there.
            StorePolicy::PreserveCovering
        } else {
            // The preceding reuse miss proves no blob can cover this result.
            StorePolicy::KnownMiss
        };
        self.store(node_idx, policy).await;
        self.release_drained_outputs(node_idx);
    }

    /// Writes `node_idx`'s value to disk as `policy` says, logging a failed write against the
    /// node. The slot then owes no blob until an install, a new store or a flush, so a failure is
    /// logged once, not on every run.
    async fn store(&mut self, node_idx: NodeIdx, policy: StorePolicy) {
        let stored = self.cache.store_node(self.program, node_idx, policy).await;
        self.log_failed_store(node_idx, stored);
    }

    /// Writes the blob a value served from RAM owes, logging a failure as [`Self::store`] does.
    async fn settle_blob_debt(&mut self, node_idx: NodeIdx) {
        let stored = self.cache.settle_blob_debt(self.program, node_idx).await;
        self.log_failed_store(node_idx, stored);
    }

    fn log_failed_store(&mut self, node_idx: NodeIdx, stored: StoreResult) {
        if let Err(error) = stored {
            self.ctx.log_node(
                self.program.program_ids[node_idx],
                LogLevel::Warn,
                format!(
                    "its value was not written to the disk cache: {}",
                    ErrorChain::new(&error)
                ),
            );
        }
    }

    /// Drops `node_idx` from this run: clears any stale cached output and records `error`,
    /// [`RunError::SkippedUpstream`] or [`RunError::CacheLoadFailed`].
    fn mark_skipped(&mut self, node_idx: NodeIdx, error: RunError) {
        self.cache.slot_mut(node_idx).clear_output();
        self.node_outcomes[node_idx] = NodeOutcome::Skipped { error };
    }

    fn has_errored_dependency(&self, node_idx: NodeIdx) -> bool {
        self.program
            .wires(node_idx)
            .any(|address| self.node_outcomes[address.node_idx].error().is_some())
    }

    /// Hands the outcome the events a freshly initialized event source arms; only events with a
    /// subscriber can fire.
    fn collect_armed_events(&mut self, node_idx: NodeIdx) {
        let program = self.program;
        let program_id = program.program_ids[node_idx];
        let event_state = &self.nodes[node_idx].event_state;
        self.outcome.armed_events.extend(
            program.events[program[node_idx].events]
                .iter()
                .enumerate()
                .filter(|(_, event)| !event.subscribers.is_empty())
                .map(|(event_idx, event)| ArmedEvent {
                    event: ProgramEvent::new(program_id, event_idx),
                    lambda: event.lambda.clone(),
                    state: event_state.clone(),
                }),
        );
    }

    /// The refusal of the first input of `node_idx` whose value its declared type cannot read,
    /// among those [`Self::collect_inputs`] resolved: a path input holding a
    /// [`PathForm::Foreign`] path, or an integer one a float with no integer.
    fn refused_input(&self, node_idx: NodeIdx) -> Option<RunError> {
        let declared = &self.program.inputs[self.program[node_idx].inputs];
        let name = |idx| self.program.input_name(node_idx, idx).to_owned();
        declared
            .iter()
            .zip(self.scratch.iter())
            .enumerate()
            .find_map(|(idx, (input, value))| match input.data_type {
                DataType::Int => match value.as_static() {
                    Some(&ConstValue::Float(float)) if value.as_i64().is_none() => {
                        Some(RunError::NotAnInteger {
                            input: name(idx),
                            value: float,
                        })
                    }
                    _ => None,
                },
                data_type if data_type.is_path() => {
                    let path = value
                        .as_fs_paths()?
                        .iter()
                        .find(|path| PathForm::of(path) == PathForm::Foreign)?;
                    Some(RunError::ForeignPath {
                        input: name(idx),
                        path: path.clone(),
                    })
                }
                _ => None,
            })
    }

    fn collect_inputs(&mut self, node_idx: NodeIdx) {
        debug_assert!(self.scratch.is_empty(), "a turn leaves the scratch empty");
        for input in &self.program.inputs[self.program[node_idx].inputs] {
            let value = match self.schedule.delivery(input) {
                // No read was planned: a bound input reads as unbound only when the run skips its
                // producer.
                Delivery::Unbound => DynamicValue::Unbound,
                Delivery::Blocked => {
                    unreachable!(
                        "a node with a blocked input is verdicted missing, so it does not run"
                    )
                }
                Delivery::Const(value) => value.into(),
                Delivery::Wire(address) => self.read_planned(address),
            };
            self.scratch.push(value);
        }
    }

    /// Whether `node_idx` keeps its value past its last reader: its mode keeps RAM, and its key can
    /// make the value a hit. Asked of a node already reached, whose stamp is final: one still
    /// [`Stamp::Deferred`] ran uncached.
    fn retains(&self, node_idx: NodeIdx) -> bool {
        self.program[node_idx].cache.caches_in_ram()
            && matches!(self.cache[node_idx].stamp(), Stamp::Keyed(_))
    }

    /// Reads `address` as one planned reader and completes the read. The last one takes the value
    /// itself, unless its node [`retains`](Self::retains) it.
    fn read_planned(&mut self, address: OutputAddr) -> DynamicValue {
        let output_idx = self.program.output_idx(address);
        let read = if self.remaining_reads.is_last(output_idx) && !self.retains(address.node_idx) {
            OutputRead::Take
        } else {
            OutputRead::Clone
        };
        let value = self
            .cache
            .read_output_port(self.program, address, read)
            .expect("a producer's output is resident until its last planned read");
        self.complete_planned_read(address);
        value
    }

    /// Abandons every bound-input read owned by a consumer that will not invoke, so producer
    /// values release once their remaining readers are gone.
    fn abandon_input_reads(&mut self, consumer_idx: NodeIdx) {
        for input in &self.program.inputs[self.program[consumer_idx].inputs] {
            if let Delivery::Wire(address) = self.schedule.delivery(input) {
                self.complete_planned_read(address);
            }
        }
    }

    /// Abandons the reads a twin that will not be served owns of its leader, one per demanded
    /// output.
    fn abandon_twin_reads(&mut self, node_idx: NodeIdx) {
        let program = self.program;
        let leader = self
            .schedule
            .twin_of(node_idx)
            .expect("a twin names its leader");
        let own = program[node_idx].outputs;
        for port_idx in own.offsets() {
            if !self.schedule.outputs.demand[own.nth(port_idx)].is_skip() {
                self.complete_planned_read(OutputAddr {
                    node_idx: leader,
                    port_idx,
                });
            }
        }
    }

    fn release_drained_outputs(&mut self, node_idx: NodeIdx) {
        if !self.retains(node_idx) && self.remaining_reads.node_drained(self.program, node_idx) {
            self.cache.slot_mut(node_idx).clear_output();
        }
    }

    /// Completes one read and releases its producer port or slot when no planned reader remains.
    ///
    /// A producer a cancel left unreached holds an earlier run's value, which the engine's release
    /// at the end of the run judges.
    fn complete_planned_read(&mut self, address: OutputAddr) {
        let output_idx = self.program.output_idx(address);
        if !self.remaining_reads.consume(output_idx)
            || matches!(self.node_outcomes[address.node_idx], NodeOutcome::Pending)
            || self.cache[address.node_idx].output_values().is_none()
        {
            return;
        }
        if self
            .remaining_reads
            .node_drained(self.program, address.node_idx)
        {
            self.release_drained_outputs(address.node_idx);
        } else if !self.retains(address.node_idx) {
            self.cache
                .slot_mut(address.node_idx)
                .clear_output_port(address.port_idx);
        }
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use crate::exec::executor::Executor;
    use crate::exec::idx::OutputIdx;

    impl Executor {
        /// How many planned reads of one output the last run left uncompleted.
        pub(crate) fn remaining_reads(&self, output_idx: OutputIdx) -> u32 {
            self.remaining_reads.counts[output_idx]
        }
    }
}

#[cfg(test)]
mod tests;
