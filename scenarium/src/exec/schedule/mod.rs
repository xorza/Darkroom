//! One run's derived state: the [`RunSchedule`] every phase between compile and execute writes,
//! and the two passes that fill it.
//!
//! [`Planner`](planner::Planner) opens it with one backward post-order DFS from the run's roots
//! (sinks, event subscribers, event-trigger owners, plus every sink when a fired event reaches a
//! [`RunSinks`](crate::graph::node::special::SpecialNode::RunSinks) sink), producing
//! `process_order` (deps before consumers) and each node's [`NodeState`]. That is purely
//! structural. [`resolve::sweep`](crate::exec::resolve::sweep) then refines the same column
//! against the cache and fills the per-output half, and the executor reads both.
//!
//! Two passes rather than two pieces of state, as a build system splits its dependency graph from
//! its up-to-date analysis (Ninja, Bazel) or a compiler its CFG from a liveness pass.
//!
//! **The order is the caller's to keep.** The buffer cannot say which pass has run. The one
//! production call site is [`ExecEngine::execute`](crate::exec::engine):
//!
//! ```text
//! Planner::plan ──▶ resolve::sweep ──▶ Executor::run
//! ```
//!
//! [`validate`](RunSchedule::validate), asserted in debug after each pass, catches a schedule
//! spanning a different program than the one it is read against.

use common::is_debug;

use crate::containers::col::Col;
use crate::containers::idx_set::IdxSet;
use crate::data::const_value::ConstValue;
use crate::decl::func::func_lambda::OutputDemand;
use crate::exec::compile::compiled_graph::{CompiledGraph, ExecBinding, ExecInput};
use crate::exec::error::{ExecError, ExecResult};
use crate::exec::idx::{NodeIdx, OutputAddr, OutputIdx};
use crate::exec::schedule::error::{RunScheduleValidationError, ScheduleCol};
use crate::exec::seeds::RunSeeds;
use crate::graph::node::special::SpecialNode;

pub(crate) mod error;
pub(crate) mod planner;

/// What becomes of one node this run: one column, written by two passes.
///
/// The planner establishes `Disabled`, `MissingInputs` and `Cut`, its positive verdict. The
/// sweep ([`resolve::sweep`](crate::exec::resolve::sweep)) then promotes the runnable nodes a
/// running consumer reads to `Run` or `Reuse`, so a runnable node nothing reads *is* a cut node.
///
/// Authoritative once resolved: a `Reuse` is never re-derived after the cut may have pruned its
/// producers. The one safe exception is a `Run` whose bound path value was not readable in time,
/// which the run loop re-stamps and may serve from cache after all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum NodeState {
    /// The backward walk never reached this node; the fill
    /// [`reset_for_program`](RunSchedule::reset_for_program) leaves behind.
    /// [`validate`](RunSchedule::validate) checks that exactly the scheduled nodes left it.
    #[default]
    Unvisited,
    /// Disabled for this run. Consumers treat it like an unbound input.
    Disabled,
    /// A required input is unsatisfied (unbound, or fed by a non-runnable producer). The verdict
    /// propagates to its consumers.
    MissingInputs,
    /// Runnable, and read by nothing that runs.
    Cut,
    /// Every demanded output is verified available, resident or covered by a digest-matched blob
    /// the run loop decodes when it reaches the node. Served without running the lambda.
    Reuse,
    /// The node must run and owns one pending read for each bound input.
    Run,
    /// An earlier node of this run, `leader`, has its digest, so it takes that node's values. It
    /// owns one pending read of each of the leader's outputs it demands, and none of its inputs.
    Twin { leader: NodeIdx },
}

impl NodeState {
    /// Whether the planner found this node able to run; unchanged by the sweep.
    ///
    /// `Unvisited` is a broken schedule, but this runs per node and per edge, so it asserts in
    /// debug and keeps the conservative `false`.
    pub(crate) fn is_runnable(self) -> bool {
        debug_assert_ne!(
            self,
            Self::Unvisited,
            "only a settled node is asked whether it runs"
        );
        !matches!(self, Self::Unvisited | Self::Disabled | Self::MissingInputs)
    }

    pub(crate) const fn missing_required_inputs(self) -> bool {
        matches!(self, Self::MissingInputs)
    }

    /// Clears this node to run, reporting whether this call did it.
    ///
    /// The only way `Run` is written. Promoting a `Disabled` or `MissingInputs` node would
    /// overwrite the verdict the outcome reports, or claim a node `process_order` lacks.
    pub(super) fn promote_to_run(&mut self) -> bool {
        let cleared = self.is_runnable();
        if cleared {
            *self = Self::Run;
        }
        cleared
    }
}

/// The per-output half of a resolved run, filled by the sweep that refines [`NodeState`]. A cut,
/// reused or blocked consumer contributes neither demand nor a reader to its producers.
#[derive(Debug, Default)]
pub(crate) struct ResolvedOutputs {
    /// Whether each output must be produced for a live reader or a host pin.
    pub(crate) demand: Col<OutputIdx, OutputDemand>,
    /// Consumers which will actually run and read each output.
    pub(crate) readers: Col<OutputIdx, u32>,
}

impl ResolvedOutputs {
    /// Clears both columns to "nothing demanded, nobody reading".
    pub(crate) fn reset(&mut self, output_count: usize) {
        self.demand.reset(output_count, OutputDemand::Skip);
        self.readers.reset(output_count, 0);
    }

    pub(crate) fn add_reader(&mut self, output_idx: OutputIdx) {
        let readers = &mut self.readers[output_idx];
        debug_assert_ne!(*readers, u32::MAX, "output reader count overflowed u32");
        *readers = readers.wrapping_add(1);
        self.demand[output_idx] = OutputDemand::Produce;
    }
}

/// Everything one run derives from the installed program: per-node verdicts, the roots the
/// backward walk started from, and per-output demand and reader counts.
///
/// One buffer rather than a plan and a resolution held apart, so a freshly planned schedule never
/// carries the previous run's demand; the single
/// [`reset_for_program`](Self::reset_for_program) rules that out. Refused: `Planned` and
/// `Resolved` views, the [typestate](https://cliffle.com/blog/rust-typestate/) pattern, as the
/// passes are three statements at one production site and the views would cost every fixture a
/// constructor.
#[derive(Debug, Default)]
pub(crate) struct RunSchedule {
    /// Post-order DFS over the dependency graph (deps before consumers), seeded from the roots.
    /// Disabled dependencies stay outside it unless they are node seeds. The sweep leaves it whole;
    /// a node it cuts stays in the order, verdicted `Cut`.
    pub(crate) process_order: Vec<NodeIdx>,
    /// The planner writes the structural verdict; the sweep refines it in place.
    pub(crate) states: Col<NodeIdx, NodeState>,
    /// What each node is to this run's roots: sinks, event subscribers, event-trigger owners and
    /// node seeds. The sweep seeds liveness from these (see
    /// [`resolve::sweep`](crate::exec::resolve::sweep)).
    ///
    /// The only record of the roots; [`roots`](Self::roots) reads them off it, ascending. Every
    /// bit is set through [`add_root`](Self::add_root) from a [`RootFlags`] constant that already
    /// carries [`RootFlags::PLAIN`], so a property off a root is unreachable.
    root_flags: Col<NodeIdx, RootFlags>,
    /// Exact per-output demand and live reader counts, written by the sweep.
    pub(crate) outputs: ResolvedOutputs,
}

/// What one node is to a run's roots: whether the walk started from it, and which of the two root
/// properties it has.
///
/// The named constants are the only way in, and each includes the root bit, so "a seeded node is
/// a root" holds by construction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RootFlags(u8);

impl RootFlags {
    /// A root with no other property: a sink or an event subscriber.
    pub(crate) const PLAIN: Self = Self(1 << 0);
    /// A node-seeded root ("run to this node"). Every output is demanded and delivered to the
    /// host, and the seed overrides the node's `disabled` flag for this run; its cache mode
    /// remains the sole RAM-retention policy.
    pub(crate) const SEEDED: Self = Self(Self::PLAIN.0 | (1 << 1));
    /// An event-owning root that must execute to initialize the shared state its event lambdas
    /// consume, so it bypasses cache reuse in the event-loop bootstrap run.
    pub(crate) const EVENT_SOURCE: Self = Self(Self::PLAIN.0 | (1 << 2));

    pub(crate) const fn is_root(self) -> bool {
        self.0 & Self::PLAIN.0 != 0
    }

    pub(crate) const fn is_seeded(self) -> bool {
        self.0 & Self::SEEDED.0 == Self::SEEDED.0
    }

    pub(crate) const fn is_event_source(self) -> bool {
        self.0 & Self::EVENT_SOURCE.0 == Self::EVENT_SOURCE.0
    }

    /// Both sets of properties, so a node reached twice keeps what each visit gave it.
    const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// What one input hands its node this run. The planner's missing-input verdict, the digest fold
/// and the run loop's input read all answer from it, so the value a node is keyed by is the value
/// it is handed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery<'a> {
    /// Nothing: no binding, or a bind to a producer disabled for this run.
    Unbound,
    /// Nothing, because the producer lacks an input of its own, which makes this input missing,
    /// optional or not. Only a node verdicted `MissingInputs` has one.
    Blocked,
    Const(&'a ConstValue),
    /// The producer port, whose producer runs or is served this run.
    Wire(OutputAddr),
}

impl RunSchedule {
    /// What `input` delivers this run. The schedule must already hold its producer's state, which
    /// the planner's post-order walk guarantees.
    pub(crate) fn delivery<'a>(&self, input: &'a ExecInput) -> Delivery<'a> {
        match &input.binding {
            ExecBinding::None => Delivery::Unbound,
            ExecBinding::Const(value) => Delivery::Const(value),
            ExecBinding::Wire(addr) => match self.states[addr.node_idx] {
                // The walk settles every `Wire` producer first, so unvisited means a broken
                // schedule.
                NodeState::Unvisited => {
                    unreachable!("post-order settles a producer before its consumer is read")
                }
                NodeState::Disabled => Delivery::Unbound,
                NodeState::MissingInputs => Delivery::Blocked,
                NodeState::Cut | NodeState::Reuse | NodeState::Run | NodeState::Twin { .. } => {
                    Delivery::Wire(*addr)
                }
            },
        }
    }

    /// Whether one input is unsatisfied: an unbound *required* port, or a bind to a producer that
    /// can't run for a missing input. Shared by the planner's verdict and the executor's outcome
    /// so the two can't drift.
    pub(crate) fn input_missing(&self, input: &ExecInput) -> bool {
        match self.delivery(input) {
            Delivery::Unbound => input.required,
            Delivery::Blocked => true,
            Delivery::Const(_) | Delivery::Wire(_) => false,
        }
    }

    /// The scheduled nodes that will run, producer-first: the schedule minus the disabled and
    /// input-blocked ones.
    pub(crate) fn executing(&self) -> impl Iterator<Item = NodeIdx> + '_ {
        self.process_order
            .iter()
            .copied()
            .filter(|&node_idx| self.states[node_idx].is_runnable())
    }

    /// Clears every column for a run over `program`, the output half included.
    pub(crate) fn reset_for_program(&mut self, program: &CompiledGraph) {
        self.process_order.clear();
        self.states
            .reset(program.e_nodes.len(), NodeState::default());
        self.root_flags
            .reset(program.e_nodes.len(), RootFlags::default());
        self.outputs.reset(program.output_types.len());
    }

    pub(crate) fn twin_of(&self, node_idx: NodeIdx) -> Option<NodeIdx> {
        match self.states[node_idx] {
            NodeState::Twin { leader } => Some(leader),
            _ => None,
        }
    }

    pub(crate) fn roots(&self) -> impl Iterator<Item = NodeIdx> + '_ {
        self.root_flags
            .iter_indexed()
            .filter(|(_, flags)| flags.is_root())
            .map(|(node_idx, _)| node_idx)
    }

    pub(crate) fn root_flags(&self, node_idx: NodeIdx) -> RootFlags {
        self.root_flags[node_idx]
    }

    /// Records `node_idx` as a walk root; a second call over it unions in the new flags.
    pub(crate) fn add_root(&mut self, node_idx: NodeIdx, flags: RootFlags) {
        debug_assert!(flags.is_root(), "every root flag carries the root bit");
        self.root_flags[node_idx] = self.root_flags[node_idx].union(flags);
    }

    /// Clears every root to run, where the sweep's liveness starts.
    pub(super) fn promote_roots(&mut self) {
        for (node_idx, flags) in self.root_flags.iter_indexed() {
            if flags.is_root() {
                self.states[node_idx].promote_to_run();
            }
        }
    }

    /// Collects the run's walk roots into `self.root_flags`: node seeds, every event subscriber,
    /// every sink node, and for the event loop every node owning a subscribed event.
    ///
    /// A [`RunSinks`](SpecialNode::RunSinks) node among a fired event's subscribers is not itself
    /// a root; it promotes the run to include every sink node ("when this event fires, re-run the
    /// whole graph").
    fn collect_roots(&mut self, program: &CompiledGraph, seeds: &RunSeeds) -> ExecResult<()> {
        // Node seeds: an id absent from the installed program is inconsistent caller state.
        for &program_id in &seeds.program_ids {
            let Some(node_idx) = program.node(program_id) else {
                return Err(ExecError::NodeSeedNotFound { program_id });
            };
            self.add_root(node_idx, RootFlags::SEEDED);
        }

        // A `RunSinks` sink is skipped as a root; it promotes this run to all sinks (below).
        let mut run_sinks = seeds.sinks;
        // A fired event names the installed program: the worker voids the events of a loop it
        // stops or rebuilds, and a graph op voids those fired before it.
        for &event in &seeds.events {
            let owner_idx = program
                .node(event.program_id)
                .expect("a fired event's emitter is in the installed program");
            let e_event = program.events[program[owner_idx].events]
                .get(event.event_idx)
                .expect("a fired event is one its emitter declares");
            for &sub_idx in &program.subscribers[e_event.subscribers] {
                if program[sub_idx].special == Some(SpecialNode::RunSinks) {
                    run_sinks = true;
                } else {
                    self.add_root(sub_idx, RootFlags::PLAIN);
                }
            }
        }

        if !run_sinks && !seeds.event_sources {
            return Ok(());
        }
        // One sweep for both whole-graph seed kinds: sinks and nodes owning a subscribed event.
        for (node_idx, e_node) in program.e_nodes.iter_indexed() {
            if e_node.disabled {
                continue;
            }
            if run_sinks && e_node.sink {
                self.add_root(node_idx, RootFlags::PLAIN);
            }
            if seeds.event_sources
                && program.events[e_node.events]
                    .iter()
                    .any(|event| !event.subscribers.is_empty())
            {
                self.add_root(node_idx, RootFlags::EVENT_SOURCE);
            }
        }
        Ok(())
    }

    /// A planned schedule is a unique post-order DFS whose bindings name valid outputs.
    pub(crate) fn validate(
        &self,
        program: &CompiledGraph,
    ) -> Result<(), RunScheduleValidationError> {
        if self.process_order.len() > program.e_nodes.len() {
            return Err(RunScheduleValidationError::OrderTooLong);
        }

        // Every column must span the program before the index reads below: a validator reports
        // corruption, never faults on it. The output columns span the flat output pool.
        for (set, len, expected) in [
            (
                ScheduleCol::States,
                self.states.len(),
                program.e_nodes.len(),
            ),
            (
                ScheduleCol::RootFlags,
                self.root_flags.len(),
                program.e_nodes.len(),
            ),
            (
                ScheduleCol::OutputDemand,
                self.outputs.demand.len(),
                program.output_types.len(),
            ),
            (
                ScheduleCol::OutputReaders,
                self.outputs.readers.len(),
                program.output_types.len(),
            ),
        ] {
            if len != expected {
                return Err(RunScheduleValidationError::SetLen { set, len, expected });
            }
        }

        let mut seen_in_order = IdxSet::default();
        seen_in_order.reset(program.e_nodes.len());
        for &node_idx in &self.process_order {
            let e_node = program
                .e_nodes
                .get(node_idx)
                .ok_or(RunScheduleValidationError::NodeOutOfRange { node_idx })?;
            let program_id = program.program_ids[node_idx];
            let inputs = program
                .inputs
                .get_span(e_node.inputs)
                .ok_or(RunScheduleValidationError::InputRange { program_id })?;
            for input in inputs {
                if let ExecBinding::Wire(addr) = &input.binding {
                    // An out-of-range target is the corruption to report, not to index past.
                    let dependency = program.e_nodes.get(addr.node_idx).ok_or(
                        RunScheduleValidationError::NodeOutOfRange {
                            node_idx: addr.node_idx,
                        },
                    )?;
                    let disabled_dependency =
                        dependency.disabled && self.states[addr.node_idx] == NodeState::Disabled;
                    if !seen_in_order.contains(addr.node_idx) && !disabled_dependency {
                        return Err(RunScheduleValidationError::BeforeDependency {
                            program_id,
                            dependency: program.program_ids[addr.node_idx],
                        });
                    }
                }
            }
            if seen_in_order.contains(node_idx) {
                return Err(RunScheduleValidationError::DuplicateNode { program_id });
            }
            seen_in_order.insert(node_idx);
        }

        // A state decided for a node the schedule left out. A scheduled `Unvisited` needs no
        // check: every reader panics on it.
        for (node_idx, _) in program.e_nodes.iter_indexed() {
            let state = self.states[node_idx];
            if !seen_in_order.contains(node_idx)
                && !matches!(state, NodeState::Unvisited | NodeState::Disabled)
            {
                return Err(RunScheduleValidationError::UnscheduledNodeDecided {
                    program_id: program.program_ids[node_idx],
                    state,
                });
            }
        }

        Ok(())
    }

    /// Debug-only assert form of [`Self::validate`].
    pub(crate) fn validate_debug(&self, program: &CompiledGraph) {
        if !is_debug() {
            return;
        }
        self.validate(program)
            .expect("run schedule invariant violated");
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use super::*;

    /// Root inspection for tests asserting on one property at a time.
    impl RunSchedule {
        pub(crate) fn seeded_roots(&self) -> Vec<NodeIdx> {
            self.roots_where(RootFlags::is_seeded)
        }

        pub(crate) fn event_source_roots(&self) -> Vec<NodeIdx> {
            self.roots_where(RootFlags::is_event_source)
        }

        fn roots_where(&self, property: fn(RootFlags) -> bool) -> Vec<NodeIdx> {
            self.roots()
                .filter(|&node_idx| property(self.root_flags[node_idx]))
                .collect()
        }

        pub(crate) fn root_flags_mut(&mut self) -> &mut Col<NodeIdx, RootFlags> {
            &mut self.root_flags
        }
    }
}

#[cfg(test)]
mod tests;
