use std::collections::BTreeSet;
use std::iter;

use glam::Vec2;
use scenarium::{
    Binding, Compiler, Compound, CompoundId, ConstValue, CustomType, CustomTypeId, DataType,
    EventDecl, EventPort, EventPorts, FloatSpan, FuncId, GhostBinding, GhostSubscription, GraphId,
    InputDecl, InputPort, InputState, Interface, Library, Node, NodeId, Numbered, OutputDecl,
    OutputPort, PortId, Ports, Subscription, SubscriptionState, TriggerPort, internals,
};

use crate::core::document::Document;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::collapse::{CollapseRefusal, collapse, expand};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::landing::Landing;
use crate::core::open_document::OpenDocument;

fn chain() -> DocumentFixture {
    let mut fixture = DocumentFixture::probes(3);
    let ids: Vec<_> = (0..3).map(|i| fixture.node(i)).collect();
    for (id, name) in ids.iter().zip(["a", "b", "c"]) {
        fixture
            .document
            .graphs
            .main_mut()
            .find_mut(*id)
            .unwrap()
            .name = Some(name.to_string());
    }
    for (from, to) in [(0, 1), (1, 2)] {
        fixture.wire(
            OutputPort::new(ids[from], PortId::new(1)),
            InputPort::new(ids[to], PortId::new(1)),
        );
    }
    fixture
}

/// The main graph's wiring by node title: each wire as `source.port -> consumer.port`, sorted,
/// for comparing graphs whose ids differ.
fn wiring(document: &Document, library: &Library) -> Vec<String> {
    let graph = document.graphs.main();
    let scope = document.graphs.scope(library, GraphId::Main);
    let name = |id| {
        graph
            .find(id)
            .map_or("?", |node| scope.title(node))
            .to_string()
    };
    let mut wires: Vec<String> = graph
        .wiring()
        .bindings()
        .map(|(input, binding)| match binding {
            Binding::Wire(source) => format!(
                "{}.{:?} -> {}.{:?}",
                name(source.node_id),
                source.port,
                name(input.node_id),
                input.port
            ),
            Binding::Const(value) => {
                format!("{value:?} -> {}.{:?}", name(input.node_id), input.port)
            }
        })
        .collect();
    wires.sort();
    wires
}

/// Collapsing `b` of the chain makes a compound of one input and one output and an instance
/// between `a` and `c`, in one history entry; expanding it puts `b` back under a fresh id, so the
/// wiring reads as before and both graphs compile.
#[test]
fn collapse_then_expand_gives_back_the_wiring_but_for_ids() {
    let fixture = chain();
    let b = fixture.node(1);
    let DocumentFixture { document, library } = fixture;
    let before = wiring(&document, &library);
    let mut open = OpenDocument::over(document);
    let mut queue = DocumentQueue::default();

    let selection = BTreeSet::from([ItemId::Node(b)]);
    let plan = collapse(open.document(), GraphId::Main, &library, &selection)
        .expect("the selection holds a node")
        .expect("the selection collapses");
    queue.push_plan(GraphId::Main, plan);
    let _ = open.drain_requests(&mut queue, &library);
    let document = open.document();
    let (id, _) = document.graphs.compounds().next().expect("one compound");
    let interface = &document.graphs.compound(id).unwrap().decl.interface;
    assert_eq!(
        (interface.inputs().len(), interface.outputs().len()),
        (1, 1)
    );
    let instance = document
        .graphs
        .main()
        .iter()
        .find(|node| node.compound() == Some(id))
        .unwrap()
        .node_id;
    assert_eq!(
        wiring(document, &library),
        [
            format!("Compound.{:?} -> c.{:?}", PortId::new(1), PortId::new(1)),
            format!("a.{:?} -> Compound.{:?}", PortId::new(1), PortId::new(1)),
        ]
    );
    assert!(
        document
            .graphs
            .graph(GraphId::Compound(id))
            .find(b)
            .is_some(),
        "b keeps its id"
    );
    Compiler::default().compile(&document.graphs, &library, &[]);
    assert!(open.can_undo());
    let _ = open.undo();
    assert_eq!(
        wiring(open.document(), &library),
        before,
        "one entry takes the collapse back"
    );
    assert!(open.document().graphs.compound(id).is_none());
    let _ = open.redo();

    let plan = expand(open.document(), GraphId::Main, &library, instance);
    queue.push_plan(GraphId::Main, plan);
    let _ = open.drain_requests(&mut queue, &library);
    let document = open.document();
    assert_eq!(wiring(document, &library), before);
    assert!(
        document.graphs.main().find(b).is_none(),
        "the expanded b takes a fresh id"
    );
    assert!(
        document.graphs.compound(id).is_some(),
        "the definition stays, unused"
    );
    Compiler::default().compile(&document.graphs, &library, &[]);
}

/// Selecting `a` and `c` but not `b`, which reads `a` and feeds `c`, would make an instance that
/// feeds itself: the collapse is refused, naming `b`; an empty selection plans nothing.
#[test]
fn a_selection_that_would_feed_itself_is_refused_naming_the_node_between() {
    let fixture = chain();
    let (a, b, c) = (fixture.node(0), fixture.node(1), fixture.node(2));
    let refused = collapse(
        &fixture.document,
        GraphId::Main,
        &fixture.library,
        &BTreeSet::from([ItemId::Node(a), ItemId::Node(c)]),
    );
    assert_eq!(
        refused.unwrap().unwrap_err(),
        CollapseRefusal::FeedsItself {
            node: b,
            name: "b".to_string()
        }
    );
    assert!(
        collapse(
            &fixture.document,
            GraphId::Main,
            &fixture.library,
            &BTreeSet::new()
        )
        .is_none()
    );
}

const FIRST: PortId = PortId::new(1);
const INNER: CompoundId = CompoundId::from_u128(1);

/// The interface of a compound that takes one `data_type` and gives one, hears a trigger and
/// fires one event, each under port 1.
fn through(data_type: DataType) -> Interface {
    Interface::new(Ports {
        inputs: vec![Numbered::new(FIRST, InputDecl::optional("in", data_type))],
        outputs: vec![Numbered::new(FIRST, OutputDecl::new("out", data_type))],
    })
    .with_event_ports(EventPorts {
        events: vec![Numbered::new(FIRST, EventDecl::new("done"))],
        trigger: Some(EventDecl::new("go")),
    })
    .unwrap()
}

/// Expand `instance` of the main graph, and hand back the document it leaves with the ids of the
/// nodes it placed.
fn expanded(fixture: DocumentFixture, instance: NodeId) -> (Document, Vec<NodeId>) {
    let DocumentFixture { document, library } = fixture;
    let before: BTreeSet<NodeId> = document.graphs.main().iter().map(|n| n.node_id).collect();
    let mut open = OpenDocument::over(document);
    let plan = expand(open.document(), GraphId::Main, &library, instance);
    let mut queue = DocumentQueue::default();
    queue.push_plan(GraphId::Main, plan);
    let report = open.drain_requests(&mut queue, &library);
    assert_eq!(report.refused, None);
    let document = open.document().clone();
    document.validate().unwrap();
    document.graphs.validate_with(&library).unwrap();
    let main = document.graphs.main();
    assert!(main.find(instance).is_none(), "the instance goes");
    let placed = main.iter().map(|node| node.node_id);
    let placed = placed.filter(|id| !before.contains(id)).collect();
    (document, placed)
}

/// What feeds an instance passes through a wire from `Inputs` straight to `Outputs`, a wire or a
/// constant, as a constant on `Outputs` does, with another node inside or none; nothing feeding it
/// leaves the consumer unbound, and so does a disabled instance, whatever feeds it.
#[test]
fn an_expand_joins_a_wire_that_passes_through() {
    let five = || Some(Binding::Const(ConstValue::Int(5)));
    for (other_inside, disabled) in [(false, false), (true, false), (false, true), (true, true)] {
        for feed in ["wire", "constant", "nothing", "constant inside"] {
            let mut fixture = DocumentFixture::default();
            let mut compound = Compound::new("inner", through(DataType::Int));
            if other_inside {
                compound.graph.add(fixture.plain_node());
            }
            let passed = match feed {
                "constant inside" => five(),
                _ => Some(Binding::wire(compound.graph.inputs_node(), FIRST)),
            };
            compound
                .graph
                .set_input_binding(InputPort::new(compound.graph.outputs_node(), FIRST), passed);
            insert_compound(&mut fixture.document, INNER, compound);
            let instance = fixture.add_instance(INNER);
            let [src, dst] = [0.0, 500.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
            let fed = match feed {
                "wire" => Some(Binding::wire(src, FIRST)),
                "constant" => five(),
                _ => None,
            };
            let main = fixture.document.graphs.main_mut();
            main.find_mut(instance).unwrap().disabled = disabled;
            main.set_input_binding(InputPort::new(instance, FIRST), fed.clone());
            main.set_input_binding(InputPort::new(dst, FIRST), Binding::wire(instance, FIRST));
            let (document, placed) = expanded(fixture, instance);
            let expected = match feed {
                _ if disabled => None,
                "constant inside" => five(),
                _ => fed,
            };
            assert_eq!(
                document
                    .graphs
                    .main()
                    .input_state(InputPort::new(dst, FIRST)),
                InputState::from(expected),
                "{feed}, another inside: {other_inside}, disabled: {disabled}"
            );
            assert_eq!(placed.len(), usize::from(other_inside));
        }
    }
}

/// A subscription through the boundary joins its legs: a node outside to the node inside its
/// trigger reaches, a node inside to the one outside an interface event reaches, and one straight
/// through; with a ghost for a leg the join is a ghost, and a disabled instance passes none
/// straight through.
#[test]
fn an_expand_joins_the_subscriptions_that_cross_it() {
    for (outer_leg_is_ghost, disabled) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        let mut fixture = DocumentFixture::default();
        let mut compound = Compound::new("inner", through(DataType::Int));
        let worker = compound.graph.add(fixture.plain_node());
        let [inputs, outputs] = [compound.graph.inputs_node(), compound.graph.outputs_node()];
        let go = EventPort::new(inputs, Interface::TRIGGER_EVENT);
        let done = TriggerPort::new(outputs, FIRST);
        compound.graph.subscribe(go, worker);
        compound
            .graph
            .subscribe(EventPort::new(worker, FIRST), done);
        compound.graph.subscribe(go, done);
        insert_compound(&mut fixture.document, INNER, compound);
        let instance = fixture.add_instance(INNER);
        let main = fixture.document.graphs.main_mut();
        main.find_mut(instance).unwrap().disabled = disabled;
        let [timer, sink] = [0.0, 500.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
        let tick = EventPort::new(timer, FIRST);
        let outer = Subscription::new(tick, instance);
        if outer_leg_is_ghost {
            let ghost = SubscriptionState::Ghost(GhostSubscription::default());
            let main = fixture.document.graphs.main_mut();
            main.set_subscription_state(outer, ghost);
        } else {
            fixture.subscribe(tick, instance);
        }
        fixture.subscribe(EventPort::new(instance, FIRST), sink);

        let (document, placed) = expanded(fixture, instance);
        let [worker] = placed[..] else {
            panic!("one node inside, {placed:?}");
        };
        let main = document.graphs.main();
        let live: BTreeSet<Subscription> = main.wiring().subscriptions().collect();
        let ghosts: BTreeSet<Subscription> = main
            .ghost_wiring()
            .subscriptions()
            .map(|(subscription, _)| subscription)
            .collect();
        let heard = Subscription::new(tick, worker);
        let passed = (!disabled).then_some(Subscription::new(tick, sink));
        let from_timer: BTreeSet<Subscription> = iter::once(heard).chain(passed).collect();
        let from_worker = Subscription::new(EventPort::new(worker, FIRST), sink);
        let (expected_live, expected_ghosts) = if outer_leg_is_ghost {
            (BTreeSet::from([from_worker]), from_timer)
        } else {
            let live = from_timer.into_iter().chain([from_worker]);
            (live.collect(), BTreeSet::new())
        };
        let case = format!("a ghost leg: {outer_leg_is_ghost}, disabled: {disabled}");
        assert_eq!(live, expected_live, "{case}");
        assert_eq!(ghosts, expected_ghosts, "{case}");
    }
}

/// A constant on the instance that the input inside does not take, as 100 is past its span, stays
/// there as a ghost; one it takes is held.
#[test]
fn an_expand_keeps_a_constant_the_inner_input_refuses_as_a_ghost() {
    let spanned = internals::stub_func(FuncId::unique(), "spanned")
        .sink()
        .input(
            1,
            InputDecl::optional("sigma", DataType::Float).float_span(FloatSpan::between(0.5, 4.0)),
        )
        .build();
    let hundred = Binding::Const(ConstValue::Float(100.0));
    let two = Binding::Const(ConstValue::Float(2.0));
    for (binding, expected) in [
        (
            hundred.clone(),
            InputState::Ghost(GhostBinding::from(hundred)),
        ),
        (two.clone(), InputState::Live(two)),
    ] {
        let mut fixture = DocumentFixture::default();
        fixture.library.add(spanned.clone());
        let mut compound = Compound::new("inner", through(DataType::Float));
        let inside = compound.graph.add(Node::from(&spanned));
        compound.graph.set_input_binding(
            InputPort::new(inside, FIRST),
            Binding::wire(compound.graph.inputs_node(), FIRST),
        );
        insert_compound(&mut fixture.document, INNER, compound);
        let instance = fixture.add_instance(INNER);
        let main = fixture.document.graphs.main_mut();
        main.set_input_binding(InputPort::new(instance, FIRST), binding);
        let (document, placed) = expanded(fixture, instance);
        let input = InputPort::new(placed[0], FIRST);
        assert_eq!(document.graphs.main().input_state(input), expected);
    }
}

/// A disabled instance runs nothing inside it, so each node it leaves is disabled; of an enabled
/// one, each node keeps its own flag.
#[test]
fn an_expand_of_a_disabled_instance_leaves_disabled_nodes() {
    for disabled in [false, true] {
        let mut fixture = DocumentFixture::default();
        let mut compound = Compound::new("inner", Interface::default());
        compound.graph.add(fixture.plain_node());
        compound.graph.add(fixture.plain_node());
        insert_compound(&mut fixture.document, INNER, compound);
        let instance = fixture.add_instance(INNER);
        let main = fixture.document.graphs.main_mut();
        main.find_mut(instance).unwrap().disabled = disabled;
        let (document, _) = expanded(fixture, instance);
        let flags: Vec<bool> = document
            .graphs
            .main()
            .iter()
            .map(|node| node.disabled)
            .collect();
        assert_eq!(flags, [disabled; 2]);
    }
}

/// A ghost on a collapsed node goes inside with it as it was: a constant, a wire and a
/// subscription between two of the nodes, the wire with its tie.
#[test]
fn a_collapse_takes_the_ghosts_of_its_nodes_inside() {
    let mut fixture = DocumentFixture::default();
    let [a, b] = [0.0, 200.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
    let [constant, wired] = [PortId::new(2), FIRST].map(|port| InputPort::new(b, port));
    let output = OutputPort::new(a, FIRST);
    let subscription = Subscription::new(EventPort::new(a, FIRST), b);
    let ghost_of = |binding| InputState::Ghost(GhostBinding::from(binding));
    let states = [
        (constant, ghost_of(Binding::Const(ConstValue::Int(5)))),
        (wired, ghost_of(Binding::Wire(output))),
    ];
    let heard = SubscriptionState::Ghost(GhostSubscription::default());
    let main = fixture.document.graphs.main_mut();
    for (input, state) in states.clone() {
        main.set_input_state(input, state);
    }
    main.set_subscription_state(subscription, heard.clone());
    let wire = WireKey::Data(DataWire {
        output,
        input: wired,
    });
    fixture.tie(Vec2::new(100.0, 50.0), [wire]);
    let DocumentFixture { document, library } = fixture;
    document.validate().unwrap();
    let mut open = OpenDocument::over(document);
    let selection = BTreeSet::from([a, b].map(ItemId::Node));
    let plan = collapse(open.document(), GraphId::Main, &library, &selection)
        .unwrap()
        .unwrap();
    let mut queue = DocumentQueue::default();
    queue.push_plan(GraphId::Main, plan);
    let _ = open.drain_requests(&mut queue, &library);

    let document = open.document();
    let (id, compound) = document.graphs.compounds().next().unwrap();
    for (input, state) in states {
        assert_eq!(compound.graph.input_state(input), state, "{input:?}");
    }
    assert_eq!(compound.graph.subscription_state(subscription), heard);
    let view = document.view(GraphId::Compound(id));
    assert_eq!(view.ties.len(), 1);
    assert!(view.routes.contains_key(&wire));
    assert!(document.main_view.ties.is_empty());
}

/// A subscription or a ghost with one end in the selection refuses the collapse, naming the node
/// outside, whichever end that is; an edge between two other nodes does not. A subscription is
/// named before a ghost that crosses beside it.
#[test]
fn a_subscription_or_a_ghost_that_crosses_the_selection_refuses_the_collapse() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Crossing {
        GhostWire,
        GhostSubscription,
        SubscriptionBesideAGhost,
    }
    for crossing in [
        Crossing::GhostWire,
        Crossing::GhostSubscription,
        Crossing::SubscriptionBesideAGhost,
    ] {
        let mut fixture = chain();
        let [a, b, c] = [0, 1, 2].map(|i| fixture.node(i));
        let d = fixture.node_at(Vec2::new(900.0, 0.0));
        let e = fixture.node_at(Vec2::new(990.0, 0.0));
        let main = fixture.document.graphs.main_mut();
        let event = EventPort::new(d, FIRST);
        if crossing == Crossing::GhostSubscription {
            main.set_subscription_state(
                Subscription::new(event, e),
                SubscriptionState::Ghost(GhostSubscription::default()),
            );
        } else {
            let ghost = GhostBinding::from(Binding::wire(d, FIRST));
            main.set_input_state(InputPort::new(e, FIRST), InputState::Ghost(ghost));
        }
        if crossing == Crossing::SubscriptionBesideAGhost {
            main.subscribe(event, e);
        }
        let DocumentFixture { document, library } = fixture;
        let collapsed = |inside: &[NodeId]| {
            let selection = inside.iter().copied().map(ItemId::Node).collect();
            collapse(&document, GraphId::Main, &library, &selection)
                .unwrap()
                .map(|_| ())
        };
        for (inside, outside) in [(d, e), (e, d)] {
            let (node, name) = (outside, "plain".to_owned());
            let refusal = if crossing == Crossing::SubscriptionBesideAGhost {
                CollapseRefusal::SubscriptionCrosses { node, name }
            } else {
                CollapseRefusal::GhostCrosses { node, name }
            };
            assert_eq!(collapsed(&[inside]), Err(refusal), "{crossing:?}");
        }
        assert_eq!(collapsed(&[a, b, c]), Ok(()));
        assert_eq!(collapsed(&[d, e]), Ok(()));
    }
}

/// A ghost node nothing saved a name for is named "Unnamed" in a refusal, as everywhere.
#[test]
fn a_refusal_names_a_nameless_ghost_node() {
    let mut fixture = DocumentFixture::default();
    let ghost = fixture.add_ghost_node(DocumentFixture::missing_node());
    let inside = fixture.node_at(Vec2::new(500.0, 0.0));
    fixture.document.graphs.main_mut().set_input_state(
        InputPort::new(inside, FIRST),
        InputState::Ghost(GhostBinding::from(Binding::wire(ghost, FIRST))),
    );
    let refused = collapse(
        &fixture.document,
        GraphId::Main,
        &fixture.library,
        &BTreeSet::from([ItemId::Node(inside)]),
    );
    assert_eq!(
        refused.unwrap().map(|_| ()),
        Err(CollapseRefusal::GhostCrosses {
            node: ghost,
            name: "Unnamed".to_owned()
        })
    );
}

/// A picker that takes only a constant, fed by its compound's own port, collapses to a port that is
/// the same picker, so the wire into it holds and the instance's value can be set.
#[test]
fn a_collapse_keeps_what_the_inputs_it_feeds_declare() {
    let config = CustomTypeId::from_u128(1);
    let preset = InputDecl::required("preset", DataType::Custom(config))
        .const_only()
        .default(ConstValue::Enum("good".to_owned()));
    let func = internals::stub_func(FuncId::unique(), "detect")
        .input(1, preset.clone())
        .output(
            1,
            OutputDecl::new("stars", DataType::Int).description("found"),
        )
        .build();
    let mut library = Library::default();
    library.add_custom_type(config, CustomType::new("Config").picks(["fast", "good"]));
    library.add(func.clone());
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(FIRST, preset.clone())],
        outputs: vec![Numbered::new(FIRST, OutputDecl::new("out", DataType::Int))],
    });
    let mut compound = Compound::new("outer", interface);
    let detect = compound.graph.add(Node::from(&func));
    let picker = InputPort::new(detect, FIRST);
    let from = Binding::wire(compound.graph.inputs_node(), FIRST);
    compound.graph.set_input_binding(picker, from.clone());
    let out = InputPort::new(compound.graph.outputs_node(), FIRST);
    compound
        .graph
        .set_input_binding(out, Binding::wire(detect, FIRST));
    let id = CompoundId::from_u128(1);
    let graph = GraphId::Compound(id);
    let mut document = Document::default();
    insert_compound(&mut document, id, compound);
    let mut open = OpenDocument::over(document);
    let selection = BTreeSet::from([ItemId::Node(detect)]);
    let plan = collapse(open.document(), graph, &library, &selection)
        .unwrap()
        .unwrap();
    let mut queue = DocumentQueue::default();
    queue.push_plan(graph, plan);
    let _ = open.drain_requests(&mut queue, &library);

    let graphs = &open.document().graphs;
    let instance = graphs
        .graph(graph)
        .iter()
        .find(|node| node.compound().is_some())
        .unwrap();
    let made = graphs.compound(instance.compound().unwrap()).unwrap();
    let interface = &made.decl.interface;
    assert_eq!(interface.inputs()[0].port, preset);
    assert_eq!(interface.outputs()[0].port, func.ports().outputs[0].port);
    let wiring = graphs.graph(graph).wiring();
    assert_eq!(
        wiring.binding(InputPort::new(instance.node_id, FIRST)),
        Some(&from)
    );
    assert_eq!(
        made.graph.wiring().binding(picker),
        Some(&Binding::wire(made.graph.inputs_node(), FIRST))
    );
    graphs.validate_with(&library).unwrap();
}

/// The ports of a new compound read down the canvas, whatever the ids: an input by its topmost
/// consumer, named after it, then by the port's place on it, and an output by its source.
#[test]
fn a_collapse_orders_its_ports_down_the_canvas() {
    let p = PortId::new;
    // Ids fall as the nodes go down, against the order they are read in.
    let mut fixture = DocumentFixture::default();
    let mut ids: Vec<NodeId> = (0..5).map(|_| fixture.node_at(Vec2::ZERO)).collect();
    ids.sort_unstable_by(|a, b| b.cmp(a));
    let [top, bottom, a, b, sink] = *ids else {
        unreachable!("five nodes");
    };
    for (node, at) in [
        (top, 0.0),
        (bottom, 300.0),
        (a, 0.0),
        (b, 300.0),
        (sink, 0.0),
    ] {
        fixture = fixture.placed(node, Vec2::new(0.0, at));
    }
    let out = |node| OutputPort::new(node, FIRST);
    for (from, to, port) in [(b, top, 2), (a, top, 3), (a, bottom, 1), (sink, bottom, 2)] {
        fixture.wire(out(from), InputPort::new(to, p(port)));
    }
    let [left, right] = [100.0, 200.0].map(|x| fixture.node_at(Vec2::new(x, 900.0)));
    fixture.wire(out(bottom), InputPort::new(left, FIRST));
    fixture.wire(out(top), InputPort::new(right, FIRST));
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    let selection = [top, bottom].map(ItemId::Node).into();
    let plan = collapse(&document, GraphId::Main, &library, &selection)
        .unwrap()
        .unwrap();
    plan.commit(&mut document, &library, &mut Landing::default())
        .unwrap();
    let main = document.graphs.main();
    let instance = main.iter().find(|node| node.compound().is_some()).unwrap();
    let interface = &document
        .graphs
        .compound(instance.compound().unwrap())
        .unwrap()
        .decl
        .interface;
    let names: Vec<&str> = interface
        .inputs()
        .iter()
        .map(|input| input.name.as_str())
        .collect();
    assert_eq!(names, ["b", "c", "b"]);
    let fed = |port| {
        main.wiring()
            .binding(InputPort::new(instance.node_id, p(port)))
    };
    let fed: Vec<_> = (1..=3).map(|port| fed(port).cloned()).collect();
    assert_eq!(fed, [b, a, sink].map(|node| Some(Binding::Wire(out(node)))));
    let reads = |node| main.wiring().binding(InputPort::new(node, FIRST)).cloned();
    let instance_out = |port| Some(Binding::wire(instance.node_id, p(port)));
    assert_eq!(reads(right), instance_out(1), "top gives the first output");
    assert_eq!(reads(left), instance_out(2));
}
