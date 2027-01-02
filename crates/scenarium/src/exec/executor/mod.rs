//! The run loop and its transient state. The `Executor` owns the shared `ctx_manager`, the invoke
//! scratch, and each node's cross-run lambda state; the cross-run output cache lives in the
//! [`RuntimeCache`]. [`Executor::run`] invokes each scheduled node's lambda and gathers one
//! [`NodeOutcome`] per node.
//!
//! **Pre-run resolution.** The loop reads a schedule
//! [`resolve::sweep`](crate::exec::resolve::sweep) has already swept, so its dispositions, demand
//! and reader counts are authoritative for the whole run. A cut node, whose cone feeds only cache
//! hits, gets [`NodeOutcome::Cut`], so a disk-cached node's stale upstream isn't recomputed on
//! reopen. The one verdict the loop improves is a `Run` whose key is `Stamp::Deferred` because a
//! Bind-delivered path value exists only once its producers settle: the loop prepares that
//! identity off-thread, re-stamps at reach time, and serves the cache on a hit.

use std::fmt;

use common::{CancelToken, SystemMemory};
use tokio::task;

use crate::containers::col::{Col, Idx};
use crate::containers::idx_set::IdxSet;
use crate::data::dynamic_value::DynamicValue;
use crate::exec::cache::runtime_cache::RuntimeCache;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::error::RunError;
use crate::exec::executor::exec_frame::ExecFrame;
use crate::exec::executor::node_runtime::NodeRuntime;
use crate::exec::executor::remaining_output_reads::RemainingOutputReads;
use crate::exec::idx::NodeIdx;
use crate::exec::report::exec_outcome::ExecOutcome;
use crate::exec::report::node_status::{NodeExecStatus, NodeStatus};
use crate::exec::report::run_reporter::RunReporter;
use crate::exec::schedule::{NodeState, RunSchedule};
use crate::identity::PortId;
use crate::identity::program_id::ProgramId;
use crate::runtime::ctx_manager::CtxManager;
use crate::runtime::node_sink::NodeSink;

mod exec_frame;
mod node_runtime;
mod remaining_output_reads;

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
    /// Never ran: an upstream dependency errored, or the cached output it was to reuse failed to
    /// load.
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
    /// The nodes wired into one the host holds the inputs of: dropping their values frees nothing.
    feeds_held: IdxSet<NodeIdx>,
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
    /// The nodes whose inputs the host keeps too, those `program` lacks among them.
    pub(crate) held: &'a [ProgramId],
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

    pub(crate) fn set_node_sink(&mut self, sink: NodeSink) {
        self.ctx_manager.node_sink = Some(sink);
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
            held,
            memory,
        } = request;

        outcome.clear();
        // Lets lambdas poll the cancel flag inside off-thread work.
        self.ctx_manager.cancel = cancel;
        self.ctx_manager.logs.clear();
        self.outcomes
            .reset_with(program.e_nodes.len(), NodeOutcome::default);
        self.remaining_reads.seed(schedule);
        self.feeds_held.reset(program.e_nodes.len());
        for node_idx in held.iter().filter_map(|&held| program.node(held)) {
            for address in program.wires(node_idx) {
                self.feeds_held.insert(address.node_idx);
            }
        }

        {
            let mut frame = ExecFrame {
                program,
                schedule,
                cache,
                remaining_reads: &mut self.remaining_reads,
                scratch: &mut self.scratch,
                node_outcomes: &mut self.outcomes,
                feeds_held: &self.feeds_held,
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
    let ports: Vec<PortId> = program.inputs[program[node_idx].inputs]
        .iter()
        .filter(|input| schedule.input_missing(input))
        .map(|input| input.port)
        .collect();
    debug_assert!(
        !ports.is_empty(),
        "a node verdicted `MissingInputs` has at least one unsatisfied port"
    );
    Some(NodeExecStatus::MissingInputs { ports })
}

#[cfg(test)]
pub(crate) mod test_internals {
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
