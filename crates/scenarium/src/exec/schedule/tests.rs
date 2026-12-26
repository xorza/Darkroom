//! The structural pass over the [`RunSchedule`](crate::exec::schedule::RunSchedule),
//! over bare programs, and the queries a planned schedule answers.

use crate::containers::col::{Col, Idx};
use crate::exec::program_event::ProgramEvent;
use crate::identity::program_id::ProgramId;

use crate::decl::func::func_lambda::OutputDemand;
use crate::exec::compile::compiled_graph::ExecBinding;
use crate::exec::error::ExecError;
use crate::exec::idx::{InputIdx, NodeIdx, OutputAddr, OutputIdx};
use crate::exec::schedule::planner::Planner;
use crate::exec::schedule::{Delivery, NodeState, RootFlags, RunSchedule};
use crate::exec::seeds::RunSeeds;
use crate::identity::NodeId;
use crate::internals::program::ProgramBuilder;

/// Root inspection for tests asserting on one property at a time.
impl RunSchedule {
    fn roots_where(&self, property: fn(RootFlags) -> bool) -> Vec<NodeIdx> {
        self.roots()
            .filter(|&node_idx| property(self.root_flags[node_idx]))
            .collect()
    }

    fn seeded_roots(&self) -> Vec<NodeIdx> {
        self.roots_where(RootFlags::is_seeded)
    }

    fn event_source_roots(&self) -> Vec<NodeIdx> {
        self.roots_where(RootFlags::is_event_source)
    }

    fn root_flags_mut(&mut self) -> &mut Col<NodeIdx, RootFlags> {
        &mut self.root_flags
    }
}

#[test]
#[cfg(debug_assertions)]
fn reader_overflow_trips_the_debug_invariant() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use crate::exec::schedule::ResolvedOutputs;

    let mut outputs = ResolvedOutputs::default();
    outputs.reset(1);
    outputs.readers[OutputIdx::from_idx(0)] = u32::MAX;

    assert!(
        catch_unwind(AssertUnwindSafe(
            || outputs.add_reader(OutputIdx::from_idx(0))
        ))
        .is_err(),
        "a graph cannot have more readers than the counter represents"
    );
}

/// The planner opens the output half too: a schedule it just filled carries zeroed demand and
/// reader columns spanning the output pool, so no previous run's counts survive.
#[test]
fn planning_resets_the_output_half_to_the_programs_pool() {
    let mut prog = ProgramBuilder::default();
    let a = prog.node().outputs(2).add();
    prog.node().sink().input(a.out(0)).outputs(1).add();

    let mut planner = Planner::default();
    let mut schedule = RunSchedule::default();
    // A stale resolution from an earlier, differently shaped run.
    schedule.outputs.reset(1);
    schedule.outputs.add_reader(OutputIdx::from_idx(0));

    planner
        .plan(prog.program(), &RunSeeds::sinks(), &mut schedule)
        .expect("every seed names an installed node");

    assert_eq!(
        schedule.outputs.demand.len(),
        3,
        "two outputs plus the sink's"
    );
    assert_eq!(schedule.outputs.readers.len(), 3);
    assert!(
        schedule
            .outputs
            .demand
            .iter()
            .all(|demand| *demand == OutputDemand::Skip)
    );
    assert!(schedule.outputs.readers.iter().all(|readers| *readers == 0));
}

#[test]
fn chain_orders_deps_before_consumers_and_schedules_all() {
    // A → B → C (C sink). The planner is structural, so nothing is pruned as cached.
    let mut prog = ProgramBuilder::default();
    let a = prog.node().outputs(1).add();
    let b = prog.node().input(a.out(0)).outputs(1).add();
    let c = prog.node().sink().input(b.out(0)).outputs(1).add();

    let mut p = prog.plan_sinks();
    p.validate(prog.program()).unwrap();
    assert_eq!(
        p.process_order,
        [a, b, c].map(|node| node.node_idx),
        "post-order: deps first"
    );
    for idx in [a, b, c] {
        assert!(p.states[idx.node_idx].is_runnable());
        assert!(!p.states[idx.node_idx].missing_required_inputs());
    }

    p.process_order.swap(0, 1);
    assert_eq!(
        p.validate(prog.program()).unwrap_err().to_string(),
        format!(
            "execution node {:?} appears before dependency {:?}",
            b.program_id, a.program_id
        )
    );
    p.states[a.node_idx] = NodeState::Disabled;
    assert_eq!(
        p.validate(prog.program()).unwrap_err().to_string(),
        format!(
            "execution node {:?} appears before dependency {:?}",
            b.program_id, a.program_id
        ),
        "a disabled verdict cannot hide an enabled dependency"
    );
    p.process_order.swap(0, 1);
    // Back to what the planner wrote, not the `Unvisited` default.
    p.states[a.node_idx] = NodeState::Cut;
    p.validate(prog.program())
        .expect("restored to a valid plan");

    // A state may not be decided for a node the schedule left out.
    let dropped = p
        .process_order
        .pop()
        .expect("the chain scheduled three nodes");
    assert_eq!(dropped, c.node_idx);
    assert_eq!(
        p.validate(prog.program()).unwrap_err().to_string(),
        format!("unscheduled node {:?} was decided Cut", c.program_id)
    );
    p.process_order.push(dropped);

    let past_the_end = NodeIdx::from_idx(prog.program().e_nodes.len());
    for (order, message) in [
        (
            vec![a.node_idx, b.node_idx, c.node_idx, a.node_idx],
            "execution order contains more entries than the program".to_owned(),
        ),
        (
            vec![a.node_idx, a.node_idx],
            format!("execution node {:?} appears more than once", a.program_id),
        ),
        (
            vec![a.node_idx, past_the_end],
            format!("execution order contains an out-of-range node index: {past_the_end:?}"),
        ),
    ] {
        let planned = std::mem::replace(&mut p.process_order, order);
        let error = p.validate(prog.program()).unwrap_err();
        assert_eq!(error.to_string(), message);
        p.process_order = planned;
    }
    let unplanned = RunSchedule::default().validate(prog.program());
    assert_eq!(
        unplanned.unwrap_err().to_string(),
        "schedule states spans 0 entries, not the program's 3"
    );

    // A binding target past the last node must not index `seen_in_order` out of range.
    let b_input = prog.program()[b.node_idx].inputs.nth(0);
    prog.program_mut().inputs[b_input].binding = ExecBinding::Wire(OutputAddr {
        node_idx: past_the_end,
        port_idx: 0,
    });
    assert_eq!(
        p.validate(prog.program()).unwrap_err().to_string(),
        format!("execution order contains an out-of-range node index: {past_the_end:?}")
    );

    // Likewise a set that no longer spans the program.
    prog.program_mut().inputs[b_input].binding = a.out(0);
    p.root_flags_mut().reset(0, RootFlags::default());
    assert_eq!(
        p.validate(prog.program()).unwrap_err().to_string(),
        "schedule root flags spans 0 entries, not the program's 3"
    );
}

/// Reading a state the walk never settled is a broken schedule and fails loudly instead of
/// answering as if the node were blocked. Checked on `input_missing`, the one such read that takes
/// the column directly.
#[test]
fn reading_an_unvisited_producer_panics() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let mut prog = ProgramBuilder::default();
    let producer = prog.node().outputs(1).add();
    let consumer = prog.node().input(producer.out(0)).outputs(1).add();

    let mut schedule = RunSchedule::default();
    schedule.reset_for_program(prog.program());
    let consumer_input = &prog.program().inputs[prog.program()[consumer.node_idx].inputs][0];

    assert!(
        catch_unwind(AssertUnwindSafe(|| schedule.input_missing(consumer_input))).is_err(),
        "an unvisited producer is a broken schedule, not an unsatisfied input"
    );
}

/// What an input delivers is decided by its binding and its producer's state, and `input_missing`
/// reads the same answer: a bound input follows its producer, a disabled producer leaves it
/// unbound, and a blocked one blocks it.
#[test]
fn delivery_follows_binding_and_producer_state() {
    fn answer<'a>(
        prog: &'a ProgramBuilder,
        schedule: &RunSchedule,
        port: InputIdx,
    ) -> (Delivery<'a>, bool) {
        let input = &prog.program().inputs[port];
        (schedule.delivery(input), schedule.input_missing(input))
    }

    let mut prog = ProgramBuilder::default();
    let producer = prog.node().outputs(1).add();
    let consumer = prog
        .node()
        .required(producer.out(0))
        .required(ExecBinding::None)
        .outputs(1)
        .add();
    let ports = prog.program()[consumer.node_idx].inputs;
    let addr = OutputAddr {
        node_idx: producer.node_idx,
        port_idx: 0,
    };

    let mut schedule = RunSchedule::default();
    schedule.reset_for_program(prog.program());

    // The bound input against each settled producer state.
    for (state, expected) in [
        (NodeState::Cut, (Delivery::Wire(addr), false)),
        (NodeState::Reuse, (Delivery::Wire(addr), false)),
        (NodeState::Run, (Delivery::Wire(addr), false)),
        (NodeState::Disabled, (Delivery::Unbound, true)),
        (NodeState::MissingInputs, (Delivery::Blocked, true)),
    ] {
        schedule.states[producer.node_idx] = state;
        assert_eq!(
            answer(&prog, &schedule, ports.nth(0)),
            expected,
            "{state:?}"
        );
    }
    assert_eq!(
        answer(&prog, &schedule, ports.nth(1)),
        (Delivery::Unbound, true)
    );
}

/// An unbound input blocks its node only when the declaration called it required, and the verdict
/// then travels down every consumer. Optionality is the only difference between the two rows.
#[test]
fn only_a_required_unbound_input_blocks_the_node_and_its_dependents() {
    for required in [true, false] {
        let mut prog = ProgramBuilder::default();
        let node = prog.node().outputs(1);
        let a = if required {
            node.required(ExecBinding::None)
        } else {
            node.input(ExecBinding::None)
        }
        .add();
        let b = prog.node().sink().input(a.out(0)).outputs(1).add();

        let p = prog.plan_sinks();
        for idx in [a, b] {
            assert_eq!(
                p.states[idx.node_idx].missing_required_inputs(),
                required,
                "node {idx:?} with required={required}"
            );
            assert_eq!(
                p.states[idx.node_idx].is_runnable(),
                !required,
                "node {idx:?} with required={required}"
            );
        }
        if !required {
            assert_eq!(
                p.process_order,
                [a, b].map(|node| node.node_idx),
                "an optional unbound input still schedules the whole chain"
            );
        }
    }
}

#[test]
fn explicit_seed_overrides_disabled_dependency_for_this_run() {
    let mut prog = ProgramBuilder::default();
    let producer = prog.node().outputs(1).add();
    prog.program_mut().by_id_mut(producer.program_id).disabled = true;
    let required = prog
        .node()
        .sink()
        .required(producer.out(0))
        .outputs(1)
        .add();
    let optional = prog.node().sink().input(producer.out(0)).outputs(1).add();

    let mut planner = Planner::default();
    let mut plan = RunSchedule::default();
    planner
        .plan(prog.program(), &RunSeeds::sinks(), &mut plan)
        .unwrap();
    assert_eq!(plan.states[producer.node_idx], NodeState::Disabled);
    assert_eq!(plan.states[required.node_idx], NodeState::MissingInputs);
    assert_eq!(plan.states[optional.node_idx], NodeState::Cut);

    planner
        .plan(
            prog.program(),
            &RunSeeds {
                program_ids: vec![producer.program_id],
                ..RunSeeds::sinks()
            },
            &mut plan,
        )
        .unwrap();
    for program_id in [producer, required, optional] {
        assert_eq!(
            plan.states[program_id.node_idx],
            NodeState::Cut,
            "the explicit producer seed makes every consumer runnable"
        );
    }
}

#[test]
#[should_panic(expected = "a compiled program is acyclic")]
fn a_dependency_cycle_is_a_broken_contract() {
    // A binds B, B binds A (A sink); the planner must stop, not loop. The forward reference is
    // spelled by index, as the node it names does not exist yet.
    let at = |node_idx: usize| {
        ExecBinding::Wire(OutputAddr {
            node_idx: NodeIdx::from_idx(node_idx),
            port_idx: 0,
        })
    };
    let mut prog = ProgramBuilder::default();
    prog.node().sink().input(at(1)).outputs(1).add();
    prog.node().input(at(0)).outputs(1).add();

    prog.try_plan(&RunSeeds::sinks()).ok();
}

#[test]
fn node_seed_schedules_only_its_cone_and_pins_it() {
    // A → B → C (C sink). Seeding B schedules only [A, B] and records B as both a root and a
    // seeded node. B's output has no scheduled consumer.
    let mut prog = ProgramBuilder::default();
    let a = prog.node().outputs(1).add();
    let b = prog.node().input(a.out(0)).outputs(1).add();
    let c = prog.node().sink().input(b.out(0)).outputs(1).add();

    // One planner and schedule across the calls below: each plan must start from nothing.
    let mut planner = Planner::default();
    let mut p = RunSchedule::default();
    planner
        .plan(prog.program(), &RunSeeds::nodes(vec![b.program_id]), &mut p)
        .expect("every seed names an installed node");

    assert_eq!(
        p.process_order,
        [a, b].map(|node| node.node_idx),
        "only B's cone, deps first"
    );
    assert_eq!(p.roots().collect::<Vec<_>>(), [b.node_idx]);
    assert_eq!(p.seeded_roots(), vec![b.node_idx]);
    assert!(p.states[a.node_idx].is_runnable());
    assert!(p.states[b.node_idx].is_runnable());
    assert_eq!(
        p.states[c.node_idx],
        NodeState::Unvisited,
        "C is upstream of nothing seeded, so the walk never reached it"
    );

    // The same seed named twice is still one root.
    let seeds = RunSeeds::nodes(vec![b.program_id, b.program_id]);
    planner
        .plan(prog.program(), &seeds, &mut p)
        .expect("every seed names an installed node");
    assert_eq!(
        p.roots().collect::<Vec<_>>(),
        [b.node_idx],
        "a repeated seed is one root"
    );
    assert_eq!(p.seeded_roots(), vec![b.node_idx]);
    assert_eq!(
        p.process_order,
        [a, b].map(|node| node.node_idx),
        "and schedules the same cone"
    );

    // Seeds named against the program's order still list their roots ascending.
    let seeds = RunSeeds::nodes(vec![b.program_id, a.program_id]);
    planner
        .plan(prog.program(), &seeds, &mut p)
        .expect("every seed names an installed node");
    assert_eq!(p.roots().collect::<Vec<_>>(), [a.node_idx, b.node_idx]);
    assert_eq!(p.seeded_roots(), vec![a.node_idx, b.node_idx]);

    // Node seeds combine with sinks: the same seed plus `sinks` schedules everything.
    let seeds = RunSeeds {
        program_ids: vec![b.program_id],
        ..RunSeeds::sinks()
    };
    planner
        .plan(prog.program(), &seeds, &mut p)
        .expect("every seed names an installed node");
    assert_eq!(p.process_order, [a, b, c].map(|node| node.node_idx));
    assert_eq!(p.seeded_roots(), vec![b.node_idx]);

    // Seeding the sink itself reaches C in two root passes; the second must add to what the
    // first left, so C is listed once and stays seeded.
    let seeds = RunSeeds {
        program_ids: vec![c.program_id],
        ..RunSeeds::sinks()
    };
    planner
        .plan(prog.program(), &seeds, &mut p)
        .expect("every seed names an installed node");
    assert_eq!(
        p.roots().collect::<Vec<_>>(),
        [c.node_idx],
        "reached twice, listed once"
    );
    assert_eq!(
        p.seeded_roots(),
        vec![c.node_idx],
        "the sinks sweep must not drop the seed the node already carried"
    );

    // A seed id absent from the program is inconsistent caller state: a hard failure.
    let bogus = ProgramId::from(NodeId::from_u128(0xdead_beef));
    let seeds = RunSeeds::nodes(vec![bogus]);
    let err = planner.plan(prog.program(), &seeds, &mut p).unwrap_err();
    assert!(matches!(err, ExecError::NodeSeedNotFound { program_id } if program_id == bogus));
}

/// A fired event's subscribers are the run's roots, and an event-source seed's its emitter; a
/// node seeded both ways is one root carrying both.
#[test]
fn an_event_seed_roots_its_subscribers_and_an_event_source_roots_its_emitter() {
    let mut prog = ProgramBuilder::default();
    let subscriber = prog.node().outputs(0).add();
    let emitter = prog.node().outputs(0).event([subscriber]).add();

    let event = ProgramEvent {
        program_id: emitter.program_id,
        event_idx: 0,
    };
    let mut planner = Planner::default();
    let mut plan = RunSchedule::default();
    planner
        .plan(prog.program(), &RunSeeds::events(vec![event]), &mut plan)
        .unwrap();
    assert_eq!(plan.roots().collect::<Vec<_>>(), [subscriber.node_idx]);
    assert_eq!(plan.process_order, [subscriber].map(|node| node.node_idx));
    assert!(plan.event_source_roots().is_empty());

    planner
        .plan(
            prog.program(),
            &RunSeeds {
                event_sources: true,
                ..Default::default()
            },
            &mut plan,
        )
        .unwrap();
    assert_eq!(plan.roots().collect::<Vec<_>>(), [emitter.node_idx]);
    assert_eq!(plan.event_source_roots(), vec![emitter.node_idx]);
    assert_eq!(plan.process_order, [emitter].map(|node| node.node_idx));

    // Seeded and an event source: the properties are independent, so one root carries both.
    planner
        .plan(
            prog.program(),
            &RunSeeds {
                event_sources: true,
                program_ids: vec![emitter.program_id],
                ..Default::default()
            },
            &mut plan,
        )
        .unwrap();
    assert_eq!(plan.roots().collect::<Vec<_>>(), [emitter.node_idx]);
    assert_eq!(plan.seeded_roots(), vec![emitter.node_idx]);
    assert_eq!(plan.event_source_roots(), vec![emitter.node_idx]);
}
