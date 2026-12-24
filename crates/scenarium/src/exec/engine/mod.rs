//! [`ExecEngine`] owns the run-side pieces (program, run schedule, planner, cross-run cache and
//! executor) and exposes `install` (phase 1's artifact) and `execute` (phases 2-3).

mod error;

use std::sync::Arc;

use common::{CancelToken, is_debug};

use crate::exec::cache::disk_store::DiskStore;
use crate::exec::cache::disk_store::error::PruneError;
use crate::exec::cache::runtime_cache::RuntimeCache;
use crate::exec::cache::runtime_cache::cache_flush_report::CacheFlushReport;
use crate::exec::cache::runtime_cache::error::CacheNodeFailure;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::engine::error::InstallValidationError;
use crate::exec::error::ExecResult;
use crate::exec::executor::{CollectRequest, Executor, MemoryProbe, RunRequest};
use crate::exec::report::exec_outcome::ExecOutcome;
use crate::exec::report::run_reporter::RunReporter;
use crate::exec::resolve;
use crate::exec::schedule::RunSchedule;
use crate::exec::schedule::planner::Planner;
use crate::exec::seeds::RunSeeds;
use crate::identity::program_id::ProgramId;
use crate::runtime::node_step::StepSink;

/// The run-side pipeline container. Compilation happens on the host
/// ([`Compiler`](crate::exec::compile::Compiler)); the engine only receives ready
/// [`CompiledGraph`]s. Not serializable: the persistent form is the [`CompiledGraph`] alone.
#[derive(Debug, Default)]
pub(crate) struct ExecEngine {
    /// The installed immutable artifact, the empty program until the first install. Replaced only
    /// by [`Self::install`] and [`Self::clear`], which move the cache slots and the executor's
    /// lambda state with it.
    compiled: Arc<CompiledGraph>,
    /// The cross-run cache, its slots aligned to `compiled`'s dense node space. It holds no
    /// artifact handle, so [`Self::install`] being the one place the two move is what keeps them
    /// the same install. [`Self::validate`] states the invariants of the pair.
    cache: RuntimeCache,
    /// The run loop and each node's lambda state, aligned to `compiled`.
    executor: Executor,
    planner: Planner,
    /// The one per-run state buffer: the schedule the planner builds, refined by the cache-aware
    /// sweep. Recycled across runs.
    schedule: RunSchedule,
    /// The runs executed so far; stamps each node a run used so memory pressure drops the least
    /// recently used first.
    runs: u64,
    /// The memory the process keeps free for everything else: during and after each run, values
    /// kept while memory allows are dropped while allocatable memory is under it. Zero keeps them
    /// all.
    ram_headroom: u64,
    /// Where the allocatable memory is read.
    memory: MemoryProbe,
    /// The attached store has not been pruned against a program yet.
    prune_owed: bool,
}

/// One run as a host asks for it: what to seed, where live feedback goes, and the token that
/// cancels it.
#[derive(Debug)]
pub(crate) struct ExecuteRequest<'a, 'r> {
    pub(crate) seeds: &'a RunSeeds,
    /// Receives progress before and after each node's lambda, ahead of the final outcome.
    pub(crate) reporter: &'a mut (dyn RunReporter + 'r),
    /// Set mid-run, it stops scheduling after the in-flight node and marks the outcome
    /// `cancelled`.
    pub(crate) cancel: CancelToken,
}

impl ExecEngine {
    pub(crate) fn is_empty(&self) -> bool {
        self.compiled.e_nodes.is_empty()
    }

    /// Install the empty program and drop every slot. The schedule keeps its buffers.
    pub(crate) fn clear(&mut self) {
        self.compiled = Arc::default();
        self.cache.clear();
        self.executor.clear();
    }

    /// Install a host-compiled [`CompiledGraph`] as the current program, reconciling the cache
    /// slots and the lambda state onto its dense node space as one operation. Infallible:
    /// everything that can go wrong went wrong at compile, on the host's thread.
    ///
    /// The schedule isn't cleared: every `execute` re-plans from scratch.
    pub(crate) fn install(&mut self, compiled: Arc<CompiledGraph>) {
        self.cache.reconcile(&self.compiled, &compiled);
        self.executor.reconcile(&self.compiled, &compiled);
        self.compiled = compiled;
        self.validate_debug();
    }

    /// What the runtime cache's resident values hold right now. The worker reads it after an
    /// install, since reconciling onto a program that dropped nodes frees their values.
    pub(crate) fn resident_cache_ram(&mut self) -> usize {
        self.cache.measure_resident_ram()
    }

    /// Send the steps each node reports to `sink`.
    pub(crate) fn set_step_sink(&mut self, sink: StepSink) {
        self.executor.set_step_sink(sink);
    }

    /// Attach `disk_store`, which owes a [`prune_store`](Self::prune_store).
    pub(crate) fn set_disk_store(&mut self, disk_store: DiskStore) {
        self.cache.set_disk_store(disk_store);
        self.prune_owed = true;
    }

    /// Prune the attached store against the installed program, once a store is attached: at the
    /// attach when a program is installed, else at the first install after it. Never against the
    /// empty program, which names no blob and would empty the folder. Answers what would not go.
    pub(crate) async fn prune_store(&mut self) -> Vec<PruneError> {
        if !self.prune_owed || self.is_empty() {
            return Vec::new();
        }
        self.prune_owed = false;
        self.cache.prune_store(&self.compiled).await
    }

    /// Keep `bytes` of memory free for everything else; see [`Self::ram_headroom`].
    pub(crate) const fn set_ram_headroom(&mut self, bytes: u64) {
        self.ram_headroom = bytes;
    }

    pub(crate) async fn evict_cache(
        &mut self,
        program_ids: impl IntoIterator<Item = ProgramId>,
    ) -> Vec<CacheNodeFailure> {
        self.cache.evict(&self.compiled, program_ids).await
    }

    /// Plan, resolve and run `request.seeds` into the caller-owned `outcome`, which also owns the
    /// events an `event_sources` seed armed.
    pub(crate) async fn execute(
        &mut self,
        request: ExecuteRequest<'_, '_>,
        outcome: &mut ExecOutcome,
    ) -> ExecResult<()> {
        let ExecuteRequest {
            seeds,
            reporter,
            cancel,
        } = request;
        // Phase 2: schedule into the reusable buffer. Purely structural: reachability,
        // topological order, missing-input verdicts and walk roots, no cache or digest state.
        //
        // The three passes below run only here, in this order over the one buffer; each asserts
        // `RunSchedule::validate` in debug, which catches a schedule spanning another program.
        let compiled: &CompiledGraph = &self.compiled;
        self.planner.plan(compiled, seeds, &mut self.schedule)?;

        // Phase 2a: prepare filesystem identities away from the async worker; the stamps are
        // reused for repeated paths and any late bound-path restamp.
        self.cache
            .prepare(compiled, self.schedule.executing(), cancel.clone())
            .await;

        // Phase 2b: cache-aware refinement into the same buffer: stamp digests, then derive
        // disposition, exact output demand and live readers. A cache-hit or blocked consumer
        // contributes no upstream demand.
        resolve::sweep(compiled, &mut self.schedule, &mut self.cache).await;

        // Phase 3: run the surviving schedule. Each node's disk cache is written the moment it
        // finishes, so earlier caches are durable even if a later node fails or the run is
        // cancelled.
        self.runs += 1;
        self.executor
            .run(
                RunRequest {
                    program: compiled,
                    schedule: &self.schedule,
                    cache: &mut self.cache,
                    reporter,
                    cancel,
                    run: self.runs,
                    ram_headroom: self.ram_headroom,
                    memory: self.memory,
                },
                outcome,
            )
            .await;

        self.cache.release_dead_outputs(compiled);

        // The resident set is final (post-eviction): total here, per-node left on the cache for
        // the reduction below.
        outcome.cache_ram_bytes = self.cache.measure_resident_ram();

        // Phase 4: reduce the run to one status row per node, last because a row carries the RAM
        // the steps above settled.
        self.executor.collect_outcome(
            CollectRequest {
                program: compiled,
                schedule: &self.schedule,
                node_ram: self.cache.node_ram(),
            },
            outcome,
        );

        Ok(())
    }

    /// Persist these nodes' resident **disk-backed** values now, as the counterpart of
    /// [`evict_cache`](Self::evict_cache) for a host that just turned a node's disk bit on while
    /// its value was already in RAM. Without it that value reaches disk only when the node next recomputes: a run that
    /// resolves to a RAM reuse never publishes a blob.
    ///
    /// A node absent from the installed program, not disk-backed, or holding nothing current is
    /// skipped.
    pub(crate) async fn flush_cache(
        &mut self,
        program_ids: impl IntoIterator<Item = ProgramId>,
    ) -> CacheFlushReport {
        self.cache.flush(&self.compiled, program_ids).await
    }

    /// [`flush_cache`](Self::flush_cache) over every installed node, for a newly attached
    /// [`DiskStore`].
    pub(crate) async fn flush_all_caches(&mut self) -> CacheFlushReport {
        self.cache.flush_all(&self.compiled).await
    }

    /// Self-consistency of the installed artifact and the cache aligned to it.
    fn validate(&self) -> Result<(), InstallValidationError> {
        let program: &CompiledGraph = &self.compiled;
        if self.cache.slot_count() != program.e_nodes.len() {
            return Err(InstallValidationError::NodeCount {
                slots: self.cache.slot_count(),
                expected: program.e_nodes.len(),
            });
        }
        if self.executor.nodes.len() != program.e_nodes.len() {
            return Err(InstallValidationError::RuntimeCount {
                runtimes: self.executor.nodes.len(),
                expected: program.e_nodes.len(),
            });
        }

        // Both columns span the program, as checked above.
        for (node_idx, e_node) in program.e_nodes.iter_indexed() {
            let program_id = program.program_ids[node_idx];
            if let Some(output_values) = self.cache[node_idx].output_values()
                && output_values.len() != e_node.outputs.len()
            {
                return Err(InstallValidationError::OutputArity { program_id });
            }
            if self.executor.nodes[node_idx].owner != e_node.func_ref {
                return Err(InstallValidationError::StateOwner { program_id });
            }
        }
        Ok(())
    }

    fn validate_debug(&self) {
        if !is_debug() {
            return;
        }
        self.validate()
            .expect("installed compiled graph invariant violated");
    }
}

#[cfg(test)]
pub(crate) mod internals {

    use crate::data::dynamic_value::DynamicValue;
    use crate::decl::func::func_lambda::OutputDemand;
    use crate::exec::cache::disk_store::DiskStore;
    use crate::exec::cache::runtime_slot::{OutputSnapshot, RuntimeSlot};
    use crate::exec::compile;
    use crate::exec::compile::compiled_graph::ExecBinding;
    use crate::exec::compile::compiled_graph::{CompiledGraph, ExecInput};
    use crate::exec::engine::ExecEngine;
    use crate::exec::error::ExecResult;
    use crate::exec::executor::MemoryProbe;
    use crate::exec::idx::NodeIdx;
    use crate::exec::resolve;
    use crate::exec::schedule::NodeState;
    use crate::exec::seeds::RunSeeds;
    use crate::graph::graph_set::GraphSet;
    use crate::identity::program_id::ProgramId;
    use crate::library::Library;

    #[derive(Debug, Default)]
    pub(crate) struct ArgumentValues {
        pub(crate) inputs: Vec<Option<DynamicValue>>,
        pub(crate) outputs: Vec<DynamicValue>,
    }

    /// Test-only inspection of the last plan's per-run flags and runtime slots.
    impl ExecEngine {
        /// The installed artifact itself; production reaches it through the methods above.
        pub(crate) fn compiled(&self) -> &CompiledGraph {
            &self.compiled
        }

        /// Compile + install in one step, the shape the in-tree tests use.
        pub(crate) fn update(&mut self, graphs: &GraphSet, library: &Library) {
            self.install(compile::Compiler::default().compile(graphs, library).into());
        }

        /// Prepare the structural plan and cache-aware resolved run without invoking lambdas.
        pub(crate) async fn prepare_exec(&mut self, seeds: &RunSeeds) -> ExecResult<()> {
            let compiled: &CompiledGraph = &self.compiled;
            self.planner.plan(compiled, seeds, &mut self.schedule)?;
            resolve::sweep(compiled, &mut self.schedule, &mut self.cache).await;
            Ok(())
        }

        /// Where a stable id sits in the installed program; a test naming a node the install does
        /// not hold fails here.
        fn node_idx(&self, program_id: ProgramId) -> NodeIdx {
            self.compiled()
                .node(program_id)
                .expect("introspection names a node of the installed program")
        }

        pub(crate) fn schedule_order(&self) -> Vec<ProgramId> {
            self.schedule
                .process_order
                .iter()
                .copied()
                .filter(|&node_idx| self.schedule.states[node_idx].is_runnable())
                .map(|node_idx| self.compiled().program_ids[node_idx])
                .collect()
        }

        pub(crate) fn node_state(&self, program_id: ProgramId) -> NodeState {
            self.schedule.states[self.node_idx(program_id)]
        }

        pub(crate) fn node_inputs(&self, program_id: ProgramId) -> &[ExecInput] {
            let program = self.compiled();
            &program.inputs[program.by_id(program_id).inputs]
        }

        pub(crate) fn node_output_demand(&self, program_id: ProgramId) -> &[OutputDemand] {
            &self.schedule.outputs.demand[self.compiled().by_id(program_id).outputs]
        }

        pub(crate) fn node_output_readers(&self, program_id: ProgramId) -> &[u32] {
            &self.schedule.outputs.readers[self.compiled().by_id(program_id).outputs]
        }

        /// Resident-only argument values: a disk-only (not-yet-hydrated) node reads back empty.
        pub(crate) fn argument_values(&self, program_id: ProgramId) -> Option<ArgumentValues> {
            let e_node = &self.compiled()[self.compiled().node(program_id)?];

            let inputs = self.compiled().inputs[e_node.inputs]
                .iter()
                .map(|input| match &input.binding {
                    ExecBinding::None => None,
                    ExecBinding::Const(value) => Some(DynamicValue::from(value)),
                    ExecBinding::Wire(address) => self.cache[address.node_idx]
                        .output_values()
                        .and_then(|outputs| outputs.get(address.port_idx as usize))
                        .cloned(),
                })
                .collect();

            let outputs = self.cache[self.node_idx(program_id)]
                .output_values()
                .map_or_default(<[DynamicValue]>::to_vec);

            Some(ArgumentValues { inputs, outputs })
        }

        /// Read the allocatable memory from `memory`, a test's fixed figure.
        pub(crate) const fn set_memory_probe(&mut self, memory: fn() -> u64) {
            self.memory = MemoryProbe(memory);
        }

        pub(crate) fn slot(&self, program_id: ProgramId) -> &RuntimeSlot {
            &self.cache[self.node_idx(program_id)]
        }

        /// The attached store, for tests that name a blob's path or corrupt one.
        pub(crate) fn disk_store(&self) -> &DiskStore {
            self.cache.disk_store()
        }

        /// Seed a node's cached output as a prior run would: set the value and stamp
        /// `produced_under` from the current digest, so the planner sees a hit.
        pub(crate) fn set_output_values(
            &mut self,
            program_id: ProgramId,
            values: Vec<DynamicValue>,
        ) {
            let node_idx = self.node_idx(program_id);
            let slot = self.cache.slot_mut(node_idx);
            let produced_under = slot.stamp().digest();
            slot.load_output(OutputSnapshot::new(values), produced_under);
        }
    }
}

#[cfg(test)]
mod tests;
