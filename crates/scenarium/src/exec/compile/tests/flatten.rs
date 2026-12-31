//! The compile's flatten: a document with compounds lowers to the program its hand-inlined twin
//! does, each node inside an instance under the path of instances down to it.

use crate::decl::cache_mode::Keep;
use std::collections::{BTreeMap, HashMap};

use super::*;
use crate::decl::ports::{InputDecl, Numbered, OutputDecl, Ports};
use crate::graph::compound::Compound;
use crate::internals::engine::TestEngine;
use crate::internals::test_graph::sets::{
    ADD, CONFIG_SINK, SINK, SRC, TICKER, library, n, node, s,
};

fn path(ids: &[u128]) -> ProgramId {
    ProgramId::new(&ids.iter().copied().map(n).collect::<Vec<_>>())
}

const ADDER: CompoundId = s(50);
const TWICE: CompoundId = s(60);

fn wire(graph: &mut Graph, consumer: (NodeId, PortId), producer: (NodeId, PortId)) {
    graph.set_input_binding(
        InputPort::new(consumer.0, consumer.1),
        Binding::wire(producer.0, producer.1),
    );
}

/// The first port of each func the library declares; `add`'s `b` is 2.
const FIRST: PortId = PortId::new(1);
const SECOND: PortId = PortId::new(2);
const A: PortId = PortId::new(101);
const B: PortId = PortId::new(102);
const SUM: PortId = PortId::new(201);
const PASS: PortId = PortId::new(202);

/// Inputs `a` and optional `b`, defaulting to 5; outputs `sum` and `pass`.
fn adder_interface() -> Interface {
    Interface::new(Ports {
        inputs: vec![
            Numbered::new(A, InputDecl::required("a", DataType::Int)),
            Numbered::new(B, InputDecl::optional("b", DataType::Int).default(5i64)),
        ],
        outputs: vec![
            Numbered::new(SUM, OutputDecl::new("sum", DataType::Int)),
            Numbered::new(PASS, OutputDecl::new("pass", DataType::Int)),
        ],
    })
}

/// `adder`: inputs `a` and `b` into node 13, an `add`; outputs its `sum`, and `pass`, which is
/// `a` wired straight through.
fn adder(library: &Library) -> Compound {
    let mut compound = Compound::new("adder", adder_interface());
    let inputs = compound.graph.inputs_node();
    let outputs = compound.graph.outputs_node();
    let graph = &mut compound.graph;
    graph.insert(n(13), node(library, ADD));
    wire(graph, (n(13), FIRST), (inputs, A));
    wire(graph, (n(13), SECOND), (inputs, B));
    wire(graph, (outputs, SUM), (n(13), FIRST));
    wire(graph, (outputs, PASS), (inputs, A));
    compound
}

#[derive(Debug, Default)]
struct Doc {
    graphs: GraphSet,
    library: Library,
}

impl Doc {
    fn compile(&self) -> CompiledGraph {
        Compiler::default().compile(&self.graphs, &self.library, &[])
    }

    fn main(&mut self) -> &mut Graph {
        self.graphs.main_mut()
    }

    /// Place an instance of `compound` in the main graph under `node_id`.
    fn place(&mut self, node_id: NodeId, compound: CompoundId) {
        let instance = Node::instance(compound);
        self.main().insert(node_id, instance);
    }
}

/// Main: `src` 1 into instance 2 of `adder`, whose `b` holds 7; `sink` 3 reads the sum and `sink`
/// 4 the passthrough.
fn adder_doc() -> Doc {
    let mut doc = Doc {
        library: library(),
        ..Doc::default()
    };
    doc.graphs.insert_compound(ADDER, adder(&doc.library));
    let [src, sink] = [SRC, SINK].map(|func_id| node(&doc.library, func_id));
    doc.main().insert(n(1), src);
    doc.place(n(2), ADDER);
    doc.main().insert(n(3), sink.clone());
    doc.main().insert(n(4), sink);
    let main = doc.main();
    wire(main, (n(2), A), (n(1), FIRST));
    main.set_input_binding(InputPort::new(n(2), B), Binding::Const(7i64.into()));
    wire(main, (n(3), FIRST), (n(2), SUM));
    wire(main, (n(4), FIRST), (n(2), PASS));
    doc
}

/// A tap is a sink of its own beside the nodes of the graphs, on one program node alone: with `adder`
/// placed twice, one on the `add` inside instance 2 reads that `add`, and no other node changes. One on
/// an instance reads what makes the value inside it, on `pass` what makes it outside. A disabled
/// instance passes nothing through and its nodes are off, but a tap on them is on.
#[test]
fn a_tap_reads_one_program_nodes_output() {
    let mut doc = adder_doc();
    doc.place(n(5), ADDER);
    doc.main().find_mut(n(5)).unwrap().disabled = true;
    wire(doc.main(), (n(5), A), (n(1), FIRST));
    let plain = doc.compile();
    let func = doc.library.by_id(SINK).unwrap();
    let cases = [
        (path(&[2, 13]), FIRST, Some(path(&[2, 13]))),
        (path(&[5, 13]), FIRST, Some(path(&[5, 13]))),
        (path(&[2]), SUM, Some(path(&[2, 13]))),
        (path(&[2]), PASS, Some(path(&[1]))),
        (path(&[1]), FIRST, Some(path(&[1]))),
        (path(&[5]), SUM, Some(path(&[5, 13]))),
        (path(&[5]), PASS, None),
    ];
    for (on, output, reads) in cases {
        let id = ProgramId::of(on.path(), n(99));
        let tap = OutputTap {
            id,
            on,
            output,
            func,
        };
        let compiled = Compiler::default().compile(&doc.graphs, &doc.library, &[tap]);
        let others = compiled.program_ids.iter().filter(|&&it| it != id);
        assert!(others.eq(plain.program_ids.iter()), "{on:?}");
        let e_node = &compiled[compiled.node(id).unwrap()];
        assert!(e_node.sink && !e_node.disabled, "{on:?}");
        let [input] = &compiled.inputs[e_node.inputs] else {
            panic!("a tap reads one output");
        };
        let read = match &input.binding {
            ExecBinding::Wire(addr) => {
                assert_eq!(addr.port_idx, 0, "{on:?}");
                Some(compiled.program_ids[addr.node_idx])
            }
            ExecBinding::None => None,
            ExecBinding::Const(value) => panic!("{on:?} gives a constant {value:?}"),
        };
        assert_eq!(read, reads, "{on:?}");
    }
}

/// Two nodes of a program under one id would answer for each other.
#[test]
#[should_panic(expected = "a tap has an id of its own")]
fn a_tap_named_as_a_node_of_the_graphs_panics() {
    let doc = adder_doc();
    let tap = OutputTap {
        id: path(&[3]),
        on: path(&[1]),
        output: FIRST,
        func: doc.library.by_id(SINK).unwrap(),
    };
    Compiler::default().compile(&doc.graphs, &doc.library, &[tap]);
}

/// Every program node's lowered form under its label, bindings and subscribers by label, so two
/// programs compare whatever ids they place nodes under.
fn labelled(
    compiled: &CompiledGraph,
    labels: &HashMap<ProgramId, &str>,
) -> BTreeMap<String, Vec<String>> {
    let label = |node_idx: NodeIdx| labels[&compiled.program_ids[node_idx]].to_owned();
    compiled
        .e_nodes
        .iter_indexed()
        .map(|(node_idx, e_node)| {
            let mut lines = vec![format!(
                "func={:?} sink={} disabled={} cache={:?} outputs={}",
                e_node.func_ref.id(),
                e_node.sink,
                e_node.disabled,
                e_node.cache,
                e_node.outputs.len(),
            )];
            lines.extend(
                compiled.inputs[e_node.inputs]
                    .iter()
                    .map(|input| match &input.binding {
                        ExecBinding::None => "none".to_owned(),
                        ExecBinding::Const(value) => format!("const {value:?}"),
                        ExecBinding::Wire(address) => {
                            format!("wire {}#{}", label(address.node_idx), address.port_idx)
                        }
                    }),
            );
            lines.extend(compiled.events[e_node.events].iter().map(|event| {
                let subscribers: Vec<String> = compiled.subscribers[event.subscribers]
                    .iter()
                    .map(|&subscriber| label(subscriber))
                    .collect();
                format!("subscribers {subscribers:?}")
            }));
            (label(node_idx), lines)
        })
        .collect()
}

/// A graph with a compound compiles to the program of its twin with the compound's nodes written
/// in by hand. The instance and both boundary nodes emit nothing; the `add` inside reads `src`
/// across the `Inputs` node and the instance's constant across both; the passthrough sink reads
/// `src` directly.
#[test]
fn a_compound_compiles_to_its_hand_inlined_twin() {
    let doc = adder_doc();
    let compiled = doc.compile();
    assert_eq!(
        compiled.program_ids.iter().copied().collect::<Vec<_>>(),
        [path(&[1]), path(&[2, 13]), path(&[3]), path(&[4])],
        "the add sorts under its instance, between nodes 1 and 3"
    );

    let mut twin = Doc {
        library: library(),
        ..Doc::default()
    };
    for (node_id, func_id) in [(1, SRC), (13, ADD), (3, SINK), (4, SINK)] {
        let node = node(&twin.library, func_id);
        twin.main().insert(n(node_id), node);
    }
    let main = twin.main();
    wire(main, (n(13), FIRST), (n(1), FIRST));
    main.set_input_binding(InputPort::new(n(13), SECOND), Binding::Const(7i64.into()));
    wire(main, (n(3), FIRST), (n(13), FIRST));
    wire(main, (n(4), FIRST), (n(1), FIRST));

    let labels = HashMap::from([
        (path(&[1]), "src"),
        (path(&[2, 13]), "add"),
        (path(&[13]), "add"),
        (path(&[3]), "sum sink"),
        (path(&[4]), "pass sink"),
    ]);
    let flattened = labelled(&compiled, &labels);
    assert_eq!(flattened, labelled(&twin.compile(), &labels));
    assert_eq!(
        flattened["add"][1..],
        ["wire src#0".to_owned(), "const Int(7)".to_owned()]
    );
    assert_eq!(flattened["pass sink"][1..], ["wire src#0".to_owned()]);
}

/// An instance's cache mode joins the node inside it that makes a value leaving it, at that
/// instance's path alone: with `adder` placed twice and instance 2 kept in RAM always, its `add`
/// keeps its value always and instance 5's while memory allows, the default; `pass` leaves `src`
/// as it was; an `add` that saves to disk and keeps nothing in RAM keeps both instance 2's RAM
/// and its own disk.
#[test]
fn an_instances_cache_mode_caches_the_values_that_leave_it() {
    let cache_of = |doc: &Doc, path: ProgramId| {
        let compiled = doc.compile();
        compiled[compiled.node(path).unwrap()].cache
    };
    let mut doc = adder_doc();
    doc.place(n(5), ADDER);
    wire(doc.main(), (n(5), A), (n(1), FIRST));
    *doc.main().find_mut(n(2)).unwrap().cache_mut().unwrap() = CacheMode::ALWAYS;
    assert_eq!(cache_of(&doc, path(&[2, 13])), CacheMode::ALWAYS);
    assert_eq!(cache_of(&doc, path(&[5, 13])), CacheMode::AUTO);
    assert_eq!(
        cache_of(&doc, path(&[1])),
        CacheMode::AUTO,
        "a passthrough's producer"
    );

    *doc.graphs
        .graph_mut(GraphId::Compound(ADDER))
        .find_mut(n(13))
        .unwrap()
        .cache_mut()
        .unwrap() = CacheMode {
        ram: Keep::Never,
        disk: true,
    };
    assert_eq!(
        cache_of(&doc, path(&[2, 13])),
        CacheMode {
            ram: Keep::Always,
            disk: true
        }
    );
    assert_eq!(
        cache_of(&doc, path(&[5, 13])),
        CacheMode {
            ram: Keep::Never,
            disk: true
        }
    );
}

/// A wire from a second `Inputs` node reads what the instance holds as one from the first does.
#[test]
fn a_second_inputs_node_reads_the_instances_bindings_as_the_first_does() {
    let doc = adder_doc();
    let mut two = adder_doc();
    let adder = two.graphs.graph_mut(GraphId::Compound(ADDER));
    adder.insert(n(14), Node::from(Boundary::Inputs));
    wire(adder, (n(13), SECOND), (n(14), B));
    let labels = HashMap::from([
        (path(&[1]), "src"),
        (path(&[2, 13]), "add"),
        (path(&[3]), "sum sink"),
        (path(&[4]), "pass sink"),
    ]);
    let compiled = labelled(&two.compile(), &labels);
    assert_eq!(compiled, labelled(&doc.compile(), &labels));
    assert_eq!(
        compiled["add"][1..],
        ["wire src#0".to_owned(), "const Int(7)".to_owned()]
    );
}

/// A const-only interface input reaches a const-only input inside by a wire from the `Inputs`
/// node, so the wire lowers to the instance's constant.
#[test]
fn a_const_only_port_lowers_to_the_instances_constant() {
    const CONFIGURED: CompoundId = s(80);
    const CONFIG: PortId = PortId::new(301);
    let library = library();
    let mut configured = Compound::new(
        "configured",
        Interface::new(Ports {
            inputs: vec![Numbered::new(
                CONFIG,
                InputDecl::required("config", DataType::Int).const_only(),
            )],
            outputs: vec![],
        }),
    );
    let inputs = configured.graph.inputs_node();
    configured.graph.insert(n(31), node(&library, CONFIG_SINK));
    wire(&mut configured.graph, (n(31), FIRST), (inputs, CONFIG));
    let mut doc = Doc {
        library,
        ..Doc::default()
    };
    doc.graphs.insert_compound(CONFIGURED, configured);
    doc.place(n(1), CONFIGURED);
    doc.main()
        .set_input_binding(InputPort::new(n(1), CONFIG), Binding::Const(3i64.into()));

    let compiled = doc.compile();
    let program = labelled(&compiled, &HashMap::from([(path(&[1, 31]), "config sink")]));
    assert_eq!(program["config sink"][1..], ["const Int(3)".to_owned()]);
}

/// Two levels down, a node's id is the path of both instances and a binding is followed out
/// through both boundaries: `add`'s `a` reaches `src` in the main graph, and its `b`, which no
/// level binds, lowers to nothing.
#[test]
fn a_nested_node_is_named_by_its_path_and_reads_across_both_boundaries() {
    let mut doc = adder_doc();
    let adder = doc.graphs.compound(ADDER).unwrap();
    let mut twice = Compound::new("twice", adder.decl.interface.clone());
    let inputs = twice.graph.inputs_node();
    let outputs = twice.graph.outputs_node();
    twice.graph.insert(n(21), Node::instance(ADDER));
    wire(&mut twice.graph, (n(21), A), (inputs, A));
    wire(&mut twice.graph, (n(21), B), (inputs, B));
    wire(&mut twice.graph, (outputs, SUM), (n(21), SUM));
    doc.graphs.insert_compound(TWICE, twice);

    doc.place(n(31), TWICE);
    wire(doc.main(), (n(31), A), (n(1), FIRST));
    wire(doc.main(), (n(3), FIRST), (n(31), SUM));

    let compiled = doc.compile();
    assert_eq!(
        compiled.program_ids.iter().copied().collect::<Vec<_>>(),
        [
            path(&[1]),
            path(&[2, 13]),
            path(&[3]),
            path(&[4]),
            path(&[31, 21, 13]),
        ]
    );
    let labels = HashMap::from([
        (path(&[1]), "src"),
        (path(&[2, 13]), "add in 2"),
        (path(&[31, 21, 13]), "add in 31"),
        (path(&[3]), "sum sink"),
        (path(&[4]), "pass sink"),
    ]);
    let program = labelled(&compiled, &labels);
    assert_eq!(
        program["add in 31"][1..],
        ["wire src#0".to_owned(), "none".to_owned()]
    );
    assert_eq!(program["sum sink"][1..], ["wire add in 31#0".to_owned()]);
}

/// Each instance expands its compound apart: two instances of `adder` are two `add` nodes. A
/// disabled instance disables every node inside it and nothing outside.
#[test]
fn each_instance_expands_apart_and_a_disabled_one_disables_its_nodes() {
    let mut doc = adder_doc();
    doc.place(n(5), ADDER);
    let main = doc.main();
    main.set_input_binding(InputPort::new(n(5), A), Binding::Const(2i64.into()));
    main.set_input_binding(InputPort::new(n(5), B), Binding::Const(3i64.into()));
    main.find_mut(n(5)).unwrap().disabled = true;

    let compiled = doc.compile();
    let labels = HashMap::from([
        (path(&[1]), "src"),
        (path(&[2, 13]), "add in 2"),
        (path(&[5, 13]), "add in 5"),
        (path(&[3]), "sum sink"),
        (path(&[4]), "pass sink"),
    ]);
    let program = labelled(&compiled, &labels);
    assert_eq!(
        program["add in 2"],
        [
            format!(
                "func={ADD:?} sink=false disabled=false cache={:?} outputs=1",
                CacheMode::AUTO
            ),
            "wire src#0".to_owned(),
            "const Int(7)".to_owned(),
        ]
    );
    assert_eq!(
        program["add in 5"],
        [
            format!(
                "func={ADD:?} sink=false disabled=true cache={:?} outputs=1",
                CacheMode::AUTO
            ),
            "const Int(2)".to_owned(),
            "const Int(3)".to_owned(),
        ]
    );
    assert!(program["src"][0].contains("disabled=false"));
}

/// A disabled instance hands on nothing of its own or from outside: a value passing through it and
/// a constant on its output are unbound past it, while a node inside stays wired, as the plan reads
/// that it is disabled.
#[test]
fn a_disabled_instance_hands_on_no_value() {
    let mut doc = adder_doc();
    doc.main().find_mut(n(2)).unwrap().disabled = true;
    let labels = HashMap::from([
        (path(&[1]), "src"),
        (path(&[2, 13]), "add in 2"),
        (path(&[3]), "sum sink"),
        (path(&[4]), "pass sink"),
    ]);
    let program = labelled(&doc.compile(), &labels);
    assert_eq!(program["sum sink"][1..], ["wire add in 2#0".to_owned()]);
    assert_eq!(program["pass sink"][1..], ["none".to_owned()]);

    let adder = doc.graphs.graph_mut(GraphId::Compound(ADDER));
    let outputs = adder.outputs_node();
    adder.set_input_binding(InputPort::new(outputs, SUM), Binding::Const(5i64.into()));
    let program = labelled(&doc.compile(), &labels);
    assert_eq!(program["sum sink"][1..], ["none".to_owned()]);
}

/// A subscription inside a compound wires the emitter and subscriber of the same instance only;
/// inside a disabled instance it wires nothing.
#[test]
fn a_subscription_inside_a_compound_stays_inside_each_instance() {
    let library = library();
    let mut ticking = Compound::new("ticking", Interface::default());
    ticking.graph.insert(n(41), node(&library, TICKER));
    ticking.graph.insert(n(42), node(&library, SINK));
    ticking.graph.subscribe(EventPort::new(n(41), FIRST), n(42));
    let id = s(70);
    let mut doc = Doc {
        library,
        ..Doc::default()
    };
    doc.graphs.insert_compound(id, ticking);
    for instance in [n(1), n(2)] {
        doc.place(instance, id);
    }
    doc.main().find_mut(n(2)).unwrap().disabled = true;

    let compiled = doc.compile();
    let labels = HashMap::from([
        (path(&[1, 41]), "ticker in 1"),
        (path(&[1, 42]), "sink in 1"),
        (path(&[2, 41]), "ticker in 2"),
        (path(&[2, 42]), "sink in 2"),
    ]);
    let program = labelled(&compiled, &labels);
    assert_eq!(program["ticker in 1"][1..], ["subscribers [\"sink in 1\"]"]);
    assert_eq!(program["ticker in 2"][1..], ["subscribers []"]);
}

/// An event crosses a compound's boundary on its interface. `relay` fires its event `out` 301
/// when its trigger `in` is triggered, by its `Inputs` node firing it into its `Outputs` node;
/// `outer` places a `relay` 61 inside, so an event goes two levels in and two out. In the main
/// graph `ticker` 1 fires into instance 2's trigger, instance 2's event lands on `sink` 3, and a
/// disabled instance 4 passes nothing on to `sink` 5: the ticker's subscribers are the first sink
/// alone, and a ticker inside `relay` that fires its `Outputs` node reaches the main graph's sink
/// too.
#[test]
fn an_event_crosses_boundaries_on_the_interface() {
    use crate::decl::ports::EventDecl;
    use crate::graph::interface::EventPorts;
    use crate::identity::TriggerPort;

    const OUT: PortId = PortId::new(301);
    const IN: PortId = Interface::TRIGGER_EVENT;
    let library = library();
    let events = || {
        Interface::default()
            .with_event_ports(EventPorts {
                events: vec![Numbered::new(OUT, EventDecl::new("out"))],
                trigger: Some(EventDecl::new("in")),
            })
            .unwrap()
    };
    let (relay_id, outer_id) = (s(80), s(81));
    let mut relay = Compound::new("relay", events());
    let (relay_in, relay_out) = (relay.graph.inputs_node(), relay.graph.outputs_node());
    relay.graph.insert(n(53), node(&library, TICKER));
    relay.graph.subscribe(
        EventPort::new(relay_in, IN),
        TriggerPort::new(relay_out, OUT),
    );
    relay.graph.subscribe(
        EventPort::new(n(53), FIRST),
        TriggerPort::new(relay_out, OUT),
    );
    let mut outer = Compound::new("outer", events());
    let (outer_in, outer_out) = (outer.graph.inputs_node(), outer.graph.outputs_node());
    outer.graph.insert(n(61), Node::instance(relay_id));
    outer.graph.subscribe(EventPort::new(outer_in, IN), n(61));
    outer
        .graph
        .subscribe(EventPort::new(n(61), OUT), TriggerPort::new(outer_out, OUT));
    let mut doc = Doc {
        library,
        ..Doc::default()
    };
    doc.graphs.insert_compound(relay_id, relay);
    doc.graphs.insert_compound(outer_id, outer);
    let ticker = node(&doc.library, TICKER);
    doc.main().insert(n(1), ticker);
    doc.place(n(2), outer_id);
    for id in [n(3), n(5)] {
        let sink = node(&doc.library, SINK);
        doc.main().insert(id, sink);
    }
    doc.place(n(4), outer_id);
    doc.main().find_mut(n(4)).unwrap().disabled = true;
    let main = doc.main();
    main.subscribe(EventPort::new(n(1), FIRST), n(2));
    main.subscribe(EventPort::new(n(1), FIRST), n(4));
    main.subscribe(EventPort::new(n(2), OUT), n(3));
    main.subscribe(EventPort::new(n(4), OUT), n(5));
    doc.graphs.validate_with(&doc.library).unwrap();

    let compiled = doc.compile();
    let labels = HashMap::from([
        (path(&[1]), "ticker"),
        (path(&[3]), "sink"),
        (path(&[5]), "sink of the disabled"),
        (path(&[2, 61, 53]), "inner ticker"),
        (path(&[4, 61, 53]), "disabled inner ticker"),
    ]);
    let program = labelled(&compiled, &labels);
    assert_eq!(program["ticker"][1..], ["subscribers [\"sink\"]"]);
    assert_eq!(program["inner ticker"][1..], ["subscribers [\"sink\"]"]);
    assert_eq!(program["disabled inner ticker"][1..], ["subscribers []"]);
}

/// A program the flatten built runs: the sum inside the instance reaches the sink, `4 + 7`, and
/// the passthrough hands `src`'s 4 on unchanged.
#[tokio::test]
async fn a_flattened_program_runs() {
    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.pure().output(DataType::Int).compute(|_| 4i64.into())
    });
    g.add("sum", NodeSpec::sum);
    g.add("sum sink", NodeSpec::records);
    g.add("pass sink", NodeSpec::records);
    let removed = g.remove("sum");
    let sum = g
        .scope()
        .decl(removed.node())
        .func()
        .expect("`sum` has a body")
        .clone();

    let mut compound = Compound::new("adder", adder_interface());
    let inputs = compound.graph.inputs_node();
    let outputs = compound.graph.outputs_node();
    let mut inner = Node::from(&sum);
    *inner.cache_mut().unwrap() = CacheMode::NEVER;
    compound.graph.insert(n(13), inner);
    wire(&mut compound.graph, (n(13), FIRST), (inputs, A));
    wire(&mut compound.graph, (n(13), SECOND), (inputs, B));
    wire(&mut compound.graph, (outputs, SUM), (n(13), FIRST));
    wire(&mut compound.graph, (outputs, PASS), (inputs, A));
    let placed = compound.clone();
    g.graphs.insert_compound(ADDER, compound);

    let [src, sum_sink, pass_sink] = ["src", "sum sink", "pass sink"].map(|name| g.id(name));
    let main = g.graph_mut();
    let instance = main.add_instance(ADDER, &placed);
    main.set_input_binding(InputPort::new(instance, A), Binding::wire(src, FIRST));
    main.set_input_binding(InputPort::new(instance, B), Binding::Const(7i64.into()));
    main.set_input_binding(
        InputPort::new(sum_sink, FIRST),
        Binding::wire(instance, SUM),
    );
    main.set_input_binding(
        InputPort::new(pass_sink, FIRST),
        Binding::wire(instance, PASS),
    );

    let mut e = TestEngine::over(g);
    let run = e.run_sinks().await;
    let mut logs = run.logs();
    logs.sort_unstable();
    assert_eq!(logs, ["11", "4"]);
}
