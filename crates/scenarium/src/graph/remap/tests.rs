use crate::data::const_value::ConstValue;
use crate::data::data_type::DataType;
use crate::decl::port_map::{NodeRemap, PortMap};
use crate::decl::ports::{InputDecl, OutputDecl};
use crate::decl::saved_decl::SavedPort;
use crate::graph::Graph;
use crate::graph::binding::Binding;
use crate::graph::error::{DetachReason, Unresolved};
use crate::graph::ghost_node::GhostNode;
use crate::graph::ghost_wiring::{GhostBinding, GhostSource, InputState};
use crate::graph::graph_set::GraphSet;
use crate::graph::manifest::Manifest;
use crate::graph::node_decl::NodeDecl;
use crate::graph::reconciled::Repair;
use crate::identity::{FuncId, GraphId, InputPort, PortId};
use crate::internals;
use crate::internals::test_graph::sets::{SINK, SRC, library, n, node};
use crate::library::Library;
use crate::library::func_redirect::FuncRedirect;
use crate::library::library_builder::LibraryBuilder;

fn p(id: u32) -> PortId {
    PortId::new(id)
}

/// `blur`: inputs 1 `x`, an `Int`, and 2 `y`, a `Float`; output 1 `out`, an `Int`.
const BLUR: FuncId = FuncId::from_u128(70);
/// `sharpen`: inputs 5 `x`, an `Int`, and 1 `z`, a `String`; output 1 `out`, an `Int`.
const SHARPEN: FuncId = FuncId::from_u128(71);
/// `soften`: input 1 `w`, a `String`, and output 1 `out`, an `Int`: no `x`, and its input 1 is
/// another port than `blur`'s.
const SOFTEN: FuncId = FuncId::from_u128(72);

fn with_filters(mut library: Library) -> Library {
    library.add(
        internals::stub_func(BLUR, "blur")
            .pure()
            .input(1, InputDecl::optional("x", DataType::Int))
            .input(2, InputDecl::optional("y", DataType::Float))
            .output(1, OutputDecl::new("out", DataType::Int))
            .build(),
    );
    library.add(
        internals::stub_func(SHARPEN, "sharpen")
            .pure()
            .input(5, InputDecl::optional("x", DataType::Int))
            .input(1, InputDecl::optional("z", DataType::String))
            .output(1, OutputDecl::new("out", DataType::Int))
            .build(),
    );
    library.add(
        internals::stub_func(SOFTEN, "soften")
            .pure()
            .input(1, InputDecl::optional("w", DataType::String))
            .output(1, OutputDecl::new("out", DataType::Int))
            .build(),
    );
    library
}

/// `blur` 2 in a graph: `src` 1 feeds `x`, `y` holds 0.5, `sink` 3 reads `out`. As `sharpen`
/// through the proposal: `src` feeds `x` 5 and `sink` reads `out` live, and 0.5 is a ghost on
/// `y` 2, under `y`'s name and type. As `soften`, which has no `x` and gives 1 to `w`: `x`'s wire
/// is a ghost on a minted id that `soften` does not give, so no load makes it live on `w`.
#[test]
fn a_replaced_node_keeps_what_the_map_names_and_ghosts_the_rest() {
    let library = with_filters(library());
    let saved = |id| NodeDecl::Func(library.by_id(id).unwrap()).saved();
    let mut graph = Graph::default();
    graph.insert(n(1), node(&library, SRC));
    graph.insert(n(2), node(&library, BLUR));
    graph.insert(n(3), node(&library, SINK));
    graph.set_input_binding(InputPort::new(n(2), p(1)), Binding::wire(n(1), p(1)));
    graph.set_input_binding(
        InputPort::new(n(2), p(2)),
        Binding::Const(ConstValue::Float(0.5)),
    );
    graph.set_input_binding(InputPort::new(n(3), p(1)), Binding::wire(n(2), p(1)));
    let set = GraphSet::from(graph.clone());
    let scope = set.scope(&library, GraphId::Main);

    let remap = NodeRemap::propose(&saved(BLUR), &saved(SHARPEN));
    let record = graph.replaced(scope, n(2), node(&library, SHARPEN), &remap);
    assert_eq!(record.node().func_id(), Some(SHARPEN));
    let live: Vec<_> = record
        .wiring()
        .bindings()
        .map(|(port, binding)| (port, binding.clone()))
        .collect();
    assert_eq!(
        live,
        [
            (InputPort::new(n(2), p(5)), Binding::wire(n(1), p(1))),
            (InputPort::new(n(3), p(1)), Binding::wire(n(2), p(1))),
        ]
    );
    assert_eq!(
        record.ghost_wiring().binding(InputPort::new(n(2), p(2))),
        Some(&GhostBinding {
            input: Some(SavedPort {
                name: "y".to_owned(),
                data_type: DataType::Float,
            }),
            source: GhostSource::Const(ConstValue::Float(0.5)),
        })
    );

    let remap = NodeRemap::propose(&saved(BLUR), &saved(SOFTEN));
    assert_eq!(
        remap.inputs.pairs(),
        [],
        "soften's 1 is a `String` named `w`"
    );
    let record = graph.replaced(scope, n(2), node(&library, SOFTEN), &remap);
    let ghost_port = |name: &str| {
        record
            .ghost_wiring()
            .bindings_on(n(2))
            .find(|(_, ghost)| ghost.input.as_ref().is_some_and(|saved| saved.name == name))
            .map_or_else(|| panic!("a ghost under {name}"), |(port, _)| port.port)
    };
    assert_ne!(ghost_port("x"), p(1), "x moves off the id soften gives `w`");
    assert_eq!(
        ghost_port("y"),
        p(2),
        "y keeps its id, which soften does not give"
    );
    assert_eq!(record.ghost_wiring().bindings_on(n(2)).count(), 2);
}

/// A load moves a node of a func the library redirects, through a chain of two, to the func it
/// ends at, its wiring through their composed map, and reports it; a ghost node of the old func
/// is moved too and attached, its ghost wire live again. `blur` was redirected to an id that
/// redirects again to `sharpen`, `x` 1 → 3 → 5.
#[test]
fn a_load_moves_a_redirected_funcs_nodes_to_the_func_its_redirects_end_at() {
    let old_blur = FuncId::from_u128(80);
    let between = FuncId::from_u128(81);
    let filters = with_filters(library());
    let blur = NodeDecl::Func(filters.by_id(BLUR).unwrap()).saved();
    let mut library = filters.into_builder();
    library.add_redirect(FuncRedirect {
        from: old_blur,
        to: between,
        remap: NodeRemap {
            inputs: PortMap::new([(p(1), p(3))]),
            outputs: PortMap::new([(p(1), p(1))]),
            events: PortMap::default(),
        },
    });
    library.add_redirect(FuncRedirect {
        from: between,
        to: SHARPEN,
        remap: NodeRemap {
            inputs: PortMap::new([(p(3), p(5))]),
            outputs: PortMap::new([(p(1), p(1))]),
            events: PortMap::default(),
        },
    });
    let library = library.build();
    assert_eq!(
        library.redirect(old_blur).map(|redirect| redirect.to),
        Some(SHARPEN),
        "the chain is followed once, at the build"
    );
    // The file saved its node of `blur` live, so its manifest lists `blur`; its ghost node was a
    // ghost at the save, so only its own saved declaration knows `blur`'s ports.
    let manifest: Manifest = [(old_blur, blur.clone())].into_iter().collect();

    let mut graph = Graph::default();
    graph.insert(n(1), node(&library, SRC));
    graph.insert(n(2), internals::unresolved_node(old_blur));
    graph.insert(n(3), node(&library, SINK));
    graph.set_input_binding(InputPort::new(n(2), p(1)), Binding::wire(n(1), p(1)));
    graph.set_input_binding(InputPort::new(n(3), p(1)), Binding::wire(n(2), p(1)));
    graph.insert_ghost_node(
        n(4),
        GhostNode {
            node: internals::unresolved_node(old_blur),
            reason: DetachReason::Unresolved(Unresolved::MissingFunc),
            saved: Some(blur),
        },
    );
    graph.set_input_state(
        InputPort::new(n(4), p(1)),
        InputState::Ghost(GhostBinding::from(Binding::wire(n(1), p(1)))),
    );
    graph.set_input_state(
        InputPort::new(n(4), p(2)),
        InputState::Ghost(GhostBinding::from(Binding::Const(ConstValue::Float(0.5)))),
    );
    let graph_before = graph.clone();
    let mut set = GraphSet::from(graph);
    let report = set.reconcile(&library, &manifest);
    assert_eq!(
        report.of(GraphId::Main)[..2],
        [n(2), n(4)].map(|node_id| Repair::Redirected {
            node_id,
            from: old_blur,
            to: SHARPEN,
        })
    );
    let main = set.main();
    assert_eq!(main.find(n(2)).unwrap().func_id(), Some(SHARPEN));
    assert_eq!(
        main.wiring().binding(InputPort::new(n(2), p(5))),
        Some(&Binding::wire(n(1), p(1)))
    );
    assert_eq!(
        main.wiring().binding(InputPort::new(n(3), p(1))),
        Some(&Binding::wire(n(2), p(1)))
    );
    assert_eq!(main.find(n(4)).unwrap().func_id(), Some(SHARPEN));
    assert_eq!(
        main.wiring().binding(InputPort::new(n(4), p(5))),
        Some(&Binding::wire(n(1), p(1))),
        "the ghost node's ghost wire is live again on its new port"
    );
    assert_eq!(
        main.ghost_wiring()
            .binding(InputPort::new(n(4), p(2)))
            .and_then(|ghost| ghost.input.clone()),
        Some(SavedPort {
            name: "y".to_owned(),
            data_type: DataType::Float,
        }),
        "the redirect names `y`, which it does not map"
    );
    set.validate_with(&library).unwrap();

    // With no manifest the ghost node's own saved declaration still names `y`.
    let mut bare = GraphSet::from(graph_before);
    bare.reconcile(&library, &Manifest::default());
    assert_eq!(
        bare.main()
            .ghost_wiring()
            .binding(InputPort::new(n(4), p(2)))
            .and_then(|ghost| ghost.input.clone())
            .map(|saved| saved.name),
        Some("y".to_owned())
    );
}

/// `blur` 2 a ghost node between `src` 1 and `sink` 3, both wires ghosts, and a ghost wire from 1
/// into another sink 4. Replaced by `sharpen`, the wires on both its sides come back live, `x` on
/// its new port 5, and the ghost between the two others stays one.
#[test]
fn a_replaced_ghost_node_takes_back_the_wires_on_both_its_sides() {
    let library = with_filters(library());
    let saved = |id| NodeDecl::Func(library.by_id(id).unwrap()).saved();
    let mut graph = Graph::default();
    graph.insert(n(1), node(&library, SRC));
    graph.insert(n(3), node(&library, SINK));
    graph.insert(n(4), node(&library, SINK));
    graph.insert_ghost_node(
        n(2),
        GhostNode {
            node: internals::unresolved_node(FuncId::from_u128(80)),
            reason: DetachReason::Unresolved(Unresolved::MissingFunc),
            saved: Some(saved(BLUR)),
        },
    );
    let [into, out, apart] = [
        (InputPort::new(n(2), p(1)), Binding::wire(n(1), p(1))),
        (InputPort::new(n(3), p(1)), Binding::wire(n(2), p(1))),
        (InputPort::new(n(4), p(1)), Binding::wire(n(1), p(1))),
    ];
    for (port, wire) in [into, out.clone(), apart.clone()] {
        graph.set_input_state(port, InputState::Ghost(GhostBinding::from(wire)));
    }
    let set = GraphSet::from(graph.clone());
    let scope = set.scope(&library, GraphId::Main);
    let remap = NodeRemap::propose(&saved(BLUR), &saved(SHARPEN));
    let record = graph.replaced(scope, n(2), node(&library, SHARPEN), &remap);
    let live: Vec<_> = record
        .wiring()
        .bindings()
        .map(|(port, binding)| (port, binding.clone()))
        .collect();
    assert_eq!(
        live,
        [(InputPort::new(n(2), p(5)), Binding::wire(n(1), p(1))), out]
    );
    assert!(record.ghost_wiring().is_empty());
    graph.detach_ghost_node(n(2));
    graph.attach_node(record);
    let kept: Vec<_> = graph
        .ghost_wiring()
        .bindings()
        .map(|(port, ghost)| (port, ghost.binding()))
        .collect();
    assert_eq!(kept, [apart]);
}

/// A func whose inputs are 1 `x`, an `Int`, and 2 `amount`, a `Float` of default 0.5.
const DIM: FuncId = FuncId::from_u128(73);
/// Inputs 1 `label`, a `String` of default "s", 4 `x`, an `Int` of default 9, and 5 `kept`, an
/// `Int` of default 6.
const TINT: FuncId = FuncId::from_u128(74);

fn with_defaults(mut library: Library) -> Library {
    let input = |name: &str, data_type, value| InputDecl::optional(name, data_type).default(value);
    library.add(
        internals::stub_func(DIM, "dim")
            .sink()
            .input(1, InputDecl::optional("x", DataType::Int))
            .input(2, input("amount", DataType::Float, ConstValue::Float(0.5)))
            .build(),
    );
    library.add(
        internals::stub_func(TINT, "tint")
            .sink()
            .input(
                1,
                input("label", DataType::String, ConstValue::String("s".into())),
            )
            .input(4, input("x", DataType::Int, ConstValue::Int(9)))
            .input(5, input("kept", DataType::Int, ConstValue::Int(6)))
            .build(),
    );
    library
}

/// `dim` 1 as `tint`, by a map of `x` 1 → 5 alone: `label` and `x` 4, which the map names nothing
/// for, take their defaults, though `label`'s id was `x`'s; 5 stays as `x` was left; `amount`
/// goes where it holds its default 0.5, as nobody set it, and is a ghost where it holds 0.7.
#[test]
fn a_moved_node_takes_and_drops_defaults_as_a_load_does() {
    let library = with_defaults(library());
    let remap = NodeRemap {
        inputs: PortMap::new([(p(1), p(5))]),
        ..NodeRemap::default()
    };
    let seeded = [
        (p(1), ConstValue::String("s".into())),
        (p(4), ConstValue::Int(9)),
    ];
    for (x, amount) in [(None, 0.5), (None, 0.7), (Some(ConstValue::Int(3)), 0.5)] {
        let mut graph = Graph::default();
        graph.insert(n(1), node(&library, DIM));
        graph.set_input_binding(InputPort::new(n(1), p(1)), x.clone().map(Binding::Const));
        graph.set_input_binding(
            InputPort::new(n(1), p(2)),
            Binding::Const(ConstValue::Float(amount)),
        );
        let set = GraphSet::from(graph.clone());
        let scope = set.scope(&library, GraphId::Main);
        let record = graph.replaced(scope, n(1), node(&library, TINT), &remap);
        let live: Vec<_> = record
            .wiring()
            .bindings()
            .map(|(port, binding)| (port.port, binding.clone()))
            .collect();
        let expected: Vec<_> = seeded
            .iter()
            .cloned()
            .chain(x.map(|x| (p(5), x)))
            .map(|(port, value)| (port, Binding::Const(value)))
            .collect();
        assert_eq!(live, expected);
        let ghosts: Vec<_> = record
            .ghost_wiring()
            .bindings()
            .map(|(port, ghost)| (port.port, ghost.binding()))
            .collect();
        let kept: &[_] = if amount == 0.5 {
            &[]
        } else {
            &[(p(2), Binding::Const(ConstValue::Float(0.7)))]
        };
        assert_eq!(ghosts, kept);
    }
}

/// A redirect to a func that gained inputs gives them their defaults, on a node the file saved
/// live and on one it saved as a ghost; the input the map names stays unbound, as it was cleared.
#[test]
fn a_redirected_node_takes_the_defaults_of_the_inputs_it_gains() {
    let old_dim = FuncId::from_u128(82);
    let defaults = with_defaults(library());
    let dim = NodeDecl::Func(defaults.by_id(DIM).unwrap()).saved();
    let mut library = defaults.into_builder();
    library.add_redirect(FuncRedirect {
        from: old_dim,
        to: TINT,
        remap: NodeRemap {
            inputs: PortMap::new([(p(1), p(5))]),
            ..NodeRemap::default()
        },
    });
    let library = library.build();
    let manifest: Manifest = [(old_dim, dim.clone())].into_iter().collect();
    let mut graph = Graph::default();
    graph.insert(n(1), internals::unresolved_node(old_dim));
    graph.insert_ghost_node(
        n(2),
        GhostNode {
            node: internals::unresolved_node(old_dim),
            reason: DetachReason::Unresolved(Unresolved::MissingFunc),
            saved: Some(dim),
        },
    );
    let mut set = GraphSet::from(graph);
    set.reconcile(&library, &manifest);
    let live: Vec<_> = set
        .main()
        .wiring()
        .bindings()
        .map(|(port, binding)| (port, binding.clone()))
        .collect();
    let expected: Vec<_> = [n(1), n(2)]
        .into_iter()
        .flat_map(|node_id| {
            [
                (p(1), ConstValue::String("s".into())),
                (p(4), ConstValue::Int(9)),
            ]
            .map(|(port, value)| (InputPort::new(node_id, port), Binding::Const(value)))
        })
        .collect();
    assert_eq!(live, expected);
    assert!(set.main().ghost_wiring().is_empty());
}

/// A redirect from a registered func, and redirects that loop, break the library's contract.
#[test]
#[should_panic(expected = "loop, run past")]
fn redirects_that_loop_are_refused() {
    let (a, b) = (FuncId::from_u128(90), FuncId::from_u128(91));
    let mut library = LibraryBuilder::default();
    for (from, to) in [(a, b), (b, a)] {
        library.add_redirect(FuncRedirect {
            from,
            to,
            remap: NodeRemap::default(),
        });
    }
    library.build();
}
