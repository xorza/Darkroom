//! The cache-aware sweep between [`plan`](crate::exec::schedule::planner::Planner::plan)
//! and [`execute`](crate::exec::executor) that refines a planned [`RunSchedule`] against the
//! [`RuntimeCache`]. The planner's answer is *what could run*; this one is *what will*.
//!
//! The cache reads the schedule to stamp its nodes and name their twins, and only this sweep
//! turns those answers into the schedule's verdicts.

use crate::decl::func::func_lambda::OutputDemand;
use crate::exec::cache::runtime_cache::RuntimeCache;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::schedule::{Delivery, NodeState, RunSchedule};

/// Stamps the planned `schedule`, then sweeps it in reverse for exact liveness and cache reuse,
/// writing into the same buffer: the [`NodeState`] column and the `outputs` half beside it.
///
/// **Mutates `cache`** only to stamp each runnable node and name its twin; a disk-cache frontier
/// is probed from its blob header here and decoded later by the run loop.
///
/// A running consumer marks exactly the producer ports it reads; reuse, missing-input nodes and
/// missing lambdas stop the walk. A producer is classified only after every downstream consumer
/// has contributed, so cache coverage is checked against exact demand, not the planner's
/// structural over-approximation.
///
/// A digest folding a Bind-delivered path value not yet readable folds to `None` here
/// ("uncacheable, must run", keeping the node's cone alive); the run loop prepares the identity
/// and re-stamps at reach time, possibly improving `Run` to a reuse.
pub(crate) async fn sweep(
    program: &CompiledGraph,
    schedule: &mut RunSchedule,
    cache: &mut RuntimeCache,
) {
    // The cache holds no program of its own, so each call names the one this schedule was planned
    // against.
    cache.stamp_digests(program, schedule);
    cache.mark_leaders(program, schedule);
    // The sweep accumulates demand and readers, so it starts from zero.
    schedule.outputs.reset(program.output_types.len());
    schedule.promote_roots();

    // Reverse process order, so every consumer has contributed its demand before a node is
    // classified. A promotion can then only overwrite the planner's `Cut` or an earlier
    // consumer's `Run`, never a settled `Reuse`.
    for &node_idx in schedule.process_order.iter().rev() {
        // `Run` is written only by a consumer or root promoting a node the planner cleared.
        if schedule.states[node_idx] != NodeState::Run {
            continue;
        }
        let e_node = &program[node_idx];

        let flags = schedule.root_flags(node_idx);
        let demand = &mut schedule.outputs.demand[e_node.outputs];
        // A node seed demands every output: the host asked for the node itself.
        if flags.is_seeded() {
            demand.fill(OutputDemand::Produce);
        }
        if !flags.is_event_source() && cache.probe_reuse(program, node_idx, demand).await {
            schedule.states[node_idx] = NodeState::Reuse;
            continue;
        }

        // An earlier node under the same digest makes the same values: this one reads each output
        // it demands from that node. Its own producers are not promoted, as a reuse's are not.
        if let Some(leader) = cache.twin_leader(node_idx) {
            schedule.states[node_idx] = NodeState::Twin { leader };
            let promoted = schedule.states[leader].promote_to_run();
            debug_assert!(promoted, "a twin's leader is runnable");
            let (own, theirs) = (e_node.outputs, program[leader].outputs);
            debug_assert_eq!(own.len(), theirs.len(), "equal digests mean equal arity");
            for port in own.offsets() {
                if !schedule.outputs.demand[own.nth(port)].is_skip() {
                    schedule.outputs.add_reader(theirs.nth(port));
                }
            }
            continue;
        }

        // A read is planned where the run loop will take one: on a `Wire` delivery. A disabled
        // producer feeding an optional input never enters `process_order`, so it delivers nothing
        // and is not promoted.
        for input in &program.inputs[e_node.inputs] {
            if let Delivery::Wire(addr) = schedule.delivery(input) {
                let promoted = schedule.states[addr.node_idx].promote_to_run();
                debug_assert!(promoted, "a delivering producer is runnable");
                schedule.outputs.add_reader(program.output_idx(addr));
            }
        }
    }

    schedule.validate_debug(program);
}

#[cfg(test)]
mod tests;
