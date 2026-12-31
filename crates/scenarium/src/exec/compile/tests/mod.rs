use std::collections::HashSet;

use super::*;
use crate::data::data_type::DataType;
use crate::decl::ports::EventDecl;
use crate::exec::compile::error::{CompiledGraphValidationError, PortPool};
use crate::graph::Graph;
use crate::graph::node::Node;
use crate::identity::FuncId;
use crate::internals;
use crate::internals::program::ProgramBuilder;
use crate::internals::test_graph::compiled::Compiled;
use crate::internals::test_graph::{NodeSpec, TestGraph};

mod flatten;

/// The artifact carries a range backstop under the subscription wiring, as the subscriber index
/// is what a run dereferences without checking.
#[test]
fn subscription_wiring_rejects_an_endpoint_outside_the_program() {
    let mut g = TestGraph::new();
    g.add("ticker", |n| {
        n.sink().event("tick", internals::stub_event())
    });
    g.add("subscriber", NodeSpec::sink);
    g.subscribe("ticker", 0, "subscriber");

    let mut compiled = g.compile();
    assert_eq!(
        compiled.subscribers("ticker", 0),
        ["subscriber"],
        "the authored subscription wired one subscriber"
    );

    // The check catches a subscriber index that names no node. The walk cannot mint one, so it is
    // corrupted by hand.
    let past_the_end = NodeIdx::from_idx(compiled.program.e_nodes.len());
    let events = compiled.node("ticker").events;
    let subscriber = compiled.program.events[events][0].subscribers.nth(0);
    compiled.program.subscribers[subscriber] = past_the_end;
    assert!(
        matches!(
            validate::validate(&compiled.program, &g.library, &[]),
            Err(CompiledGraphValidationError::MissingEventSubscriber { subscriber, .. })
                if subscriber == past_the_end
        ),
        "a subscriber past the node vector is caught by validation"
    );
}

/// The binding-integrity backstops. A real compile can't reach either arm, so corrupt a compiled
/// program's interned address two ways and check both still fire.
#[test]
fn validation_rejects_a_binding_that_does_not_name_a_real_output() {
    let g = wired_pair(DataType::Int, DataType::Int);
    let bound_input = |compiled: &Compiled| {
        let e_node = compiled.node("consumer");
        assert!(
            matches!(compiled.binding("consumer", 0), ExecBinding::Wire(_)),
            "the fixture wires a binding to corrupt"
        );
        e_node.inputs.nth(0)
    };

    // One past the last node: the address names no node at all.
    let mut compiled = g.compile();
    let past_the_end = NodeIdx::from_idx(compiled.program.e_nodes.len());
    let input = bound_input(&compiled);
    compiled.program.inputs[input].binding = ExecBinding::Wire(OutputAddr {
        node_idx: past_the_end,
        port_idx: 0,
    });
    assert!(
        matches!(
            validate::validate(&compiled.program, &g.library, &[]),
            Err(CompiledGraphValidationError::MissingBindingTarget { target, .. })
                if target.node_idx == past_the_end
        ),
        "a bind past the node vector is a missing target"
    );

    // A real node, one past its last output port.
    let mut compiled = g.compile();
    let input = bound_input(&compiled);
    let ExecBinding::Wire(address) = compiled.program.inputs[input].binding else {
        unreachable!("bound_input selected a bind")
    };
    let port_idx = compiled.program[address.node_idx].outputs.offsets().end;
    compiled.program.inputs[input].binding = ExecBinding::Wire(OutputAddr {
        node_idx: address.node_idx,
        port_idx,
    });
    assert!(
        matches!(
            validate::validate(&compiled.program, &g.library, &[]),
            Err(CompiledGraphValidationError::BindingOutputOutOfRange { target, .. })
                if target.port_idx == port_idx
        ),
        "a bind past the producer's last port is out of range"
    );
}

/// One sort settles the program's dense node order. Ids are uuids, so authoring order says
/// nothing about adoption order: the id column is the authored set, sorted.
///
/// The one fixture that picks its own ids: `TestGraph` numbers nodes in declaration order, which
/// would make "sorted" and "authored" the same list. Here they descend.
#[test]
fn dense_order_is_id_order() {
    let mut fixture = TestGraph::new();
    fixture.add("src", |n| n.pure().output(DataType::Int));
    let func = fixture.library.by_name("src").unwrap().clone();

    let mut graph = Graph::default();
    let authored = (0..8u128).map(|i| NodeId::from_u128(8 - i));
    for node_id in authored {
        graph.insert(node_id, Node::from(&func));
    }
    let compiled = Compiler::default().compile(&GraphSet::from(graph), &fixture.library, &[]);

    let program_ids: Vec<_> = compiled.program_ids.iter().copied().collect();
    let expected: Vec<ProgramId> = (1..=8u128)
        .map(|id| ProgramId::from(NodeId::from_u128(id)))
        .collect();
    assert_eq!(program_ids, expected, "nodes are adopted in id order");
    for (idx, program_id) in expected.into_iter().enumerate() {
        assert_eq!(compiled.node(program_id), Some(NodeIdx::from_idx(idx)));
    }
}

#[test]
fn validation_returns_compiled_mismatches() {
    let missing_func = FuncId::unique();
    let mut prog = ProgramBuilder::default();
    let node = prog.node().func(missing_func).add();

    assert_eq!(
        validate::validate(prog.program(), &Library::default(), &[])
            .unwrap_err()
            .to_string(),
        format!(
            "execution node {:?} references missing func {missing_func:?}",
            node.program_id
        )
    );
    assert!(prog.program().contains(node.program_id));
    assert!(!prog.program().contains(ProgramId::from(NodeId::unique())));
}

/// The arity and range faults carry the pool they found, so each of the six faults comes out a
/// distinct sentence.
#[test]
fn a_pool_fault_names_the_pool_it_found() {
    let program_id = ProgramId::from(NodeId::from_u128(1));
    let pools = [PortPool::Input, PortPool::Output, PortPool::Event];

    let arity: Vec<String> = pools
        .iter()
        .map(|&pool| CompiledGraphValidationError::Arity { program_id, pool }.to_string())
        .collect();
    let range: Vec<String> = pools
        .iter()
        .map(|&pool| CompiledGraphValidationError::Range { program_id, pool }.to_string())
        .collect();

    assert_eq!(
        arity[0],
        format!("execution node {program_id:?} input arity does not match its function")
    );
    assert_eq!(
        range[2],
        format!("execution node {program_id:?} event range is out of bounds")
    );

    let all: HashSet<&String> = arity.iter().chain(range.iter()).collect();
    assert_eq!(
        all.len(),
        6,
        "each pool and question reads distinctly: {all:?}"
    );
}

/// Everything one compile observably produced, in a deterministic order and the **stable id
/// space**, so two artifacts can't match by an index coincidence.
fn summary(compiled: &CompiledGraph, authored: &[ProgramId]) -> Vec<String> {
    let mut out = Vec::new();
    for (node_idx, e_node) in compiled.e_nodes.iter_indexed() {
        let program_id = compiled.program_ids[node_idx];
        out.push(format!(
            "node {program_id:?} func={:?} sink={} disabled={} cache={:?} special={:?}",
            e_node.func_ref.id(),
            e_node.sink,
            e_node.disabled,
            e_node.cache,
            e_node.special,
        ));
        for (idx, input) in compiled.inputs[e_node.inputs].iter().enumerate() {
            let binding = match &input.binding {
                ExecBinding::None => "none".to_string(),
                ExecBinding::Const(value) => format!("const {value:?}"),
                ExecBinding::Wire(address) => format!(
                    "bind {:?}#{}",
                    compiled.program_ids[address.node_idx], address.port_idx
                ),
            };
            out.push(format!(
                "  in {:?} required={} {:?} {binding}",
                &compiled.input_names[e_node.inputs.nth(idx as u32)],
                input.required,
                input.data_type
            ));
        }
        out.push(format!("  outputs {}", e_node.outputs.len()));
        for event in &compiled.events[e_node.events] {
            let subscribers: Vec<_> = compiled.subscribers[event.subscribers]
                .iter()
                .map(|&idx| compiled.program_ids[idx])
                .collect();
            out.push(format!("  event subscribers={subscribers:?}"));
        }
    }
    for &program_id in authored {
        out.push(format!(
            "authored {program_id:?} compiled={}",
            compiled.contains(program_id),
        ));
    }
    out
}

/// Every buffer a compile fills is reused, so the hazard is one compile's leftovers reaching the
/// next: compiling a differently shaped graph first must leave the second artifact identical to
/// a fresh `Compiler`'s.
#[test]
fn a_reused_compiler_produces_what_a_fresh_one_does() {
    // A wider graph with more ports and an event, so any carried-over pool, run length or
    // subscriber list shows as a difference.
    let mut warmup = TestGraph::new();
    warmup.add("emitter", |n| {
        n.pure()
            .output(DataType::String)
            .output(DataType::Float)
            .event("tick", internals::stub_event())
    });
    warmup.add("consumer", |n| {
        n.sink().input(DataType::String).input(DataType::Float)
    });
    warmup.wire("emitter", "consumer");
    warmup.wire(("emitter", 1), ("consumer", 1));
    warmup.subscribe("emitter", 0, "consumer");

    let subject = TestGraph::source_sink_loose();
    let authored: Vec<ProgramId> = ["source", "sink", "loose"]
        .iter()
        .map(|name| ProgramId::from(subject.id(name)))
        .collect();

    let mut reused = Compiler::default();
    reused.compile(&warmup.graphs, &warmup.library, &[]);
    let after_reuse = reused.compile(&subject.graphs, &subject.library, &[]);
    let fresh = Compiler::default().compile(&subject.graphs, &subject.library, &[]);

    assert_eq!(
        summary(&after_reuse, &authored),
        summary(&fresh, &authored),
        "a compile carried something over from the one before it"
    );
    // The summary is only worth comparing if it saw the whole artifact.
    assert_eq!(after_reuse.e_nodes.len(), 3);
}

/// The same graph twice through one `Compiler`: reused buffers must not accumulate.
#[test]
fn recompiling_one_graph_does_not_accumulate_in_the_reused_buffers() {
    let g = TestGraph::source_sink_loose();
    let authored: Vec<ProgramId> = ["source", "sink", "loose"]
        .iter()
        .map(|name| ProgramId::from(g.id(name)))
        .collect();
    let mut compiler = Compiler::default();

    let first = compiler.compile(&g.graphs, &g.library, &[]);
    let first_summary = summary(&first, &authored);
    let second = compiler.compile(&g.graphs, &g.library, &[]);

    assert_eq!(summary(&second, &authored), first_summary);
    assert_eq!(second.inputs.len(), first.inputs.len());
    assert!(second.output_types.iter().eq(first.output_types.iter()));
}

/// A producer declaring one output of `out_ty` and an unwired consumer with one required input of
/// `in_ty`.
fn pair(out_ty: DataType, in_ty: DataType) -> TestGraph {
    let mut g = TestGraph::new();
    g.add("producer", |n| n.pure().output(out_ty));
    g.add("consumer", |n| n.sink().input(in_ty));
    g
}

/// [`pair`] with the producer wired into the consumer.
fn wired_pair(out_ty: DataType, in_ty: DataType) -> TestGraph {
    let mut g = pair(out_ty, in_ty);
    g.wire("producer", "consumer");
    g
}

/// A node's port runs come from its func's arity, packed in placement order.
#[test]
fn packs_one_port_run_per_node_from_its_declaration() {
    let g = pair(DataType::Int, DataType::Int);
    let compiled = g.compile();

    let producer = compiled.node("producer");
    let consumer = compiled.node("consumer");
    assert_eq!((producer.outputs.len(), producer.inputs.len()), (1, 0));
    assert_eq!((consumer.outputs.len(), consumer.inputs.len()), (0, 1));
    assert_eq!(
        compiled.program.output_types.len(),
        1,
        "one output port across both nodes"
    );
    assert_eq!(compiled.program.inputs.len(), 1);
    assert_eq!(
        producer.outputs.range().start,
        0,
        "the only run starts the pool"
    );
}

/// A wire is interned to the producer's dense address as the walk resolves it: the right node
/// index, and the position of the output whose id the wire names.
#[test]
fn interns_a_wire_to_the_producers_dense_address() {
    let g = wired_pair(DataType::Int, DataType::Int);
    let compiled = g.compile();

    let ExecBinding::Wire(address) = *compiled.binding("consumer", 0) else {
        panic!(
            "expected an interned bind, got {:?}",
            compiled.binding("consumer", 0)
        );
    };
    assert_eq!(
        address,
        OutputAddr {
            node_idx: compiled.idx("producer"),
            port_idx: 0,
        },
    );
    // ...and that address resolves into the producer's own output run, wherever the sort put it.
    assert_eq!(
        compiled.program.output_idx(address).idx(),
        compiled.node("producer").outputs.range().start,
    );
    assert!(
        compiled.program.inputs[compiled.node("consumer").inputs.nth(0)].required,
        "the declaration's flag travels with the port"
    );
}

/// A port is found by its id wherever its func declares it: this func numbers each side against
/// its order, so input 1, output 1 and event 1 are each the second of their side.
#[test]
fn a_port_lands_at_its_declared_position_whatever_its_number() {
    use crate::decl::ports::{InputDecl, OutputDecl};
    use crate::identity::EventPort;
    use crate::identity::PortId;

    let swapped = internals::stub_func(FuncId::unique(), "swapped")
        .sink()
        .input(2, InputDecl::optional("first", DataType::Int))
        .input(1, InputDecl::optional("second", DataType::Int))
        .output(2, OutputDecl::new("first", DataType::Int))
        .output(1, OutputDecl::new("second", DataType::Int))
        .event(2, EventDecl::new("first"), internals::stub_event())
        .event(1, EventDecl::new("second"), internals::stub_event())
        .build();
    let mut library = Library::default();
    library.add(swapped.clone());
    let mut graph = Graph::default();
    let (a, b) = (graph.add_func_node(&swapped), graph.add_func_node(&swapped));
    graph.set_input_binding(
        InputPort::new(b, PortId::new(1)),
        Binding::wire(a, PortId::new(1)),
    );
    graph.set_input_binding(
        InputPort::new(b, PortId::new(2)),
        Binding::Const(ConstValue::Int(7)),
    );
    graph.subscribe(EventPort::new(a, PortId::new(1)), b);

    let compiled = Compiler::default().compile(&GraphSet::from(graph), &library, &[]);
    let a_idx = compiled.node(ProgramId::from(a)).unwrap();
    let b_idx = compiled.node(ProgramId::from(b)).unwrap();
    let inputs = &compiled.inputs[compiled[b_idx].inputs];
    assert!(matches!(
        inputs[0].binding,
        ExecBinding::Const(ConstValue::Int(7))
    ));
    assert!(matches!(
        inputs[1].binding,
        ExecBinding::Wire(OutputAddr { node_idx, port_idx: 1 }) if node_idx == a_idx
    ));
    let events = &compiled.events[compiled[a_idx].events];
    assert!(compiled.subscribers[events[0].subscribers].is_empty());
    assert_eq!(compiled.subscribers[events[1].subscribers], [b_idx]);
}
/// A graph that breaks the load contract is the host's bug, so the compile stops in every build,
/// naming the binding the load or edit gate should have refused.
#[test]
#[should_panic(expected = "breaks the load contract: the binding on")]
fn a_graph_that_breaks_the_contract_panics_naming_the_breach() {
    wired_pair(DataType::String, DataType::Int).compile();
}

/// A const travels through verbatim.
#[test]
fn lowers_a_const_verbatim() {
    let mut g = pair(DataType::Int, DataType::Int);
    g.constant("consumer", 0, 7i64);
    assert!(matches!(
        g.compile().binding("consumer", 0),
        ExecBinding::Const(ConstValue::Int(7))
    ));
}

/// A disabled node keeps its place in the program; the flag rides along for the planner.
#[test]
fn carries_the_disabled_flag_without_dropping_the_node() {
    let mut g = TestGraph::new();
    g.add("producer", |n| n.pure().output(DataType::Int));
    g.disable("producer");
    let compiled = g.compile();

    assert_eq!(compiled.program.e_nodes.len(), 1);
    assert!(compiled.node("producer").disabled);
}

/// Each event port gets its declared lambda and exactly the subscribers this graph wires to it,
/// including for an emitter placed after its subscriber.
#[test]
fn wires_each_event_with_the_subscribers_resolved_for_it() {
    let mut g = TestGraph::new();
    g.add("emitter", |n| {
        n.event("quiet", internals::stub_event())
            .event("subscribed", internals::stub_event())
    });
    g.add("subscriber", NodeSpec::sink);
    g.subscribe("emitter", 1, "subscriber");

    let compiled = g.compile();
    assert_eq!(compiled.node("emitter").events.len(), 2);
    assert!(
        compiled.subscribers("emitter", 0).is_empty(),
        "the unsubscribed port carries no subscriber"
    );
    assert_eq!(compiled.subscribers("emitter", 1), ["subscriber"]);
    assert_eq!(
        compiled.program.subscribers.len(),
        1,
        "one column holds every event's subscribers"
    );

    // The subscription names event 2, which the program finds at its position.
    g.edit_func("emitter", |decl| {
        decl.events.reverse();
        decl.event_lambdas.reverse();
    });
    let compiled = g.compile();
    assert_eq!(compiled.subscribers("emitter", 0), ["subscriber"]);
    assert!(compiled.subscribers("emitter", 1).is_empty());
}

/// A subscription whose emitter or subscriber is disabled wires nothing.
#[test]
fn drops_subscriptions_that_cannot_fire() {
    /// Which end of the edge, if either, the document disabled.
    #[derive(Clone, Copy, Debug)]
    enum Disabled {
        Neither,
        Emitter,
        Subscriber,
    }
    let build = |disabled: Disabled| {
        let mut g = TestGraph::new();
        g.add("emitter", |n| {
            n.event("e0", internals::stub_event())
                .event("e1", internals::stub_event())
        });
        g.add("subscriber", NodeSpec::sink);
        g.subscribe("emitter", 1, "subscriber");
        match disabled {
            Disabled::Neither => {}
            Disabled::Emitter => g.disable("emitter"),
            Disabled::Subscriber => g.disable("subscriber"),
        }
        let compiled = g.compile();
        (0..2)
            .map(|event_idx| compiled.subscribers("emitter", event_idx).len())
            .sum::<usize>()
    };

    assert_eq!(build(Disabled::Neither), 1, "the live subscription wires");
    assert_eq!(
        build(Disabled::Emitter),
        0,
        "a disabled emitter fires nothing"
    );
    assert_eq!(
        build(Disabled::Subscriber),
        0,
        "a disabled subscriber receives nothing"
    );
}

/// An event fired over one program stands over the next while its emitter does, with the same func,
/// and something there hears it.
#[test]
fn a_fired_event_stands_over_a_program_that_would_fire_it_too() {
    type Edit = fn(&mut TestGraph);
    let build = |edit: Edit| {
        let mut g = TestGraph::new();
        g.add("emitter", |n| {
            n.event("e0", internals::stub_event())
                .event("e1", internals::stub_event())
        });
        g.add("subscriber", NodeSpec::sink);
        g.add("bystander", NodeSpec::sink);
        g.subscribe("emitter", 1, "subscriber");
        edit(&mut g);
        g
    };
    let before = build(|_| {});
    let [e0, e1] = [0, 1].map(|event_idx| before.event("emitter", event_idx));
    let prev = before.program();
    let edits: [(&str, Edit, bool); 7] = [
        ("nothing", |_| {}, true),
        ("another node", |g| drop(g.remove("bystander")), true),
        ("the emitter", |g| drop(g.remove("emitter")), false),
        (
            "its func",
            |g| g.edit_func("emitter", |f| f.revision = 1),
            false,
        ),
        ("its switch", |g| g.disable("emitter"), false),
        ("the subscriber", |g| drop(g.remove("subscriber")), false),
        (
            "the subscription",
            |g| g.unsubscribe("emitter", 1, "subscriber"),
            false,
        ),
    ];
    for (edited, edit, keeps) in edits {
        let next = build(edit).program();
        assert_eq!(next.keeps_event(&prev, e1), keeps, "{edited}");
        assert!(!next.keeps_event(&prev, e0), "nothing hears it: {edited}");
        assert!(!next.keeps_event(&CompiledGraph::default(), e1), "{edited}");
    }
}

/// The program nodes inside a path are one run of the sorted ids, nested instances included; the
/// main graph's path holds them all.
#[test]
fn the_nodes_within_a_path_are_the_ids_that_begin_with_it() {
    use crate::identity::instance_path::InstancePath;
    use crate::identity::program_id::ProgramId;
    use crate::identity::{FuncId, NodeId};

    let n = NodeId::from_u128;
    let id = |ids: &[u128]| ProgramId::new(&ids.iter().copied().map(n).collect::<Vec<_>>());
    let all = [
        id(&[1]),
        id(&[2, 5]),
        id(&[2, 6]),
        id(&[2, 7, 8]),
        id(&[3, 4]),
        id(&[9]),
    ];
    let program = CompiledGraph::bare(all.map(|id| (id, FuncId::from_u128(1))));
    let within = |path: &[u128]| {
        let path = InstancePath::new(&path.iter().copied().map(n).collect::<Vec<_>>());
        program.program_ids_within(path).collect::<Vec<_>>()
    };
    assert_eq!(within(&[]), all);
    assert_eq!(within(&[2]), [id(&[2, 5]), id(&[2, 6]), id(&[2, 7, 8])]);
    assert_eq!(within(&[2, 7]), [id(&[2, 7, 8])]);
    assert_eq!(
        within(&[7]),
        [],
        "an instance nested elsewhere is no path of its own"
    );
    assert_eq!(within(&[4]), []);
}
