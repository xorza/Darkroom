use std::collections::{BTreeMap, BTreeSet};
use std::iter;

use common::internals::with_unknown_field::WithUnknownField;
use glam::Vec2;
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DataType, EventPort, GhostBinding,
    GhostSubscription, GraphId, InputDecl, InputPort, InputState, Interface, Library, Node, NodeId,
    Numbered, OutputPort, PortId, Ports, Subscription, SubscriptionState,
};

use crate::core::clip::{Clip, HEADER};
use crate::core::document::Document;
use crate::core::document::compound_side::ReadOnly;
use crate::core::document::graph_view::{GraphView, NodePlacement};
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::tie::TieId;
use crate::core::edit::compound_intent::{CompoundIntent, Mark};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::open_document::OpenDocument;
use crate::core::open_document::edit_report::EditReport;

/// A document holding compound `id`, one node inside it, and one instance of it in the main
/// graph; returns the instance's id.
fn holder(fixture: &mut DocumentFixture, id: CompoundId) -> NodeId {
    let mut compound = Compound::new("Denoise", Interface::default());
    compound.graph.add(fixture.plain_node());
    insert_compound(&mut fixture.document, id, compound);
    fixture.add_instance(id)
}

fn paste(open: &mut OpenDocument, library: &Library, text: &str) -> EditReport {
    let clip = Clip::parse(text).expect("the text is a clip");
    let mut queue = DocumentQueue::default();
    let plan = clip.paste(
        open.document(),
        GraphId::Main,
        library,
        Vec2::new(40.0, 40.0),
    );
    queue.push_plan(GraphId::Main, plan);
    open.drain_requests(&mut queue, library)
}

/// The clip of `node` alone.
fn clip_of(fixture: &DocumentFixture, node: NodeId) -> Clip {
    let selection = BTreeSet::from([ItemId::Node(node)]);
    Clip::copy(
        &fixture.document,
        GraphId::Main,
        &fixture.library,
        &selection,
    )
    .expect("the selection holds a node")
}

fn placed(document: &Document) -> Vec<CompoundId> {
    let mut placed: Vec<CompoundId> = document
        .graphs
        .main()
        .iter()
        .filter_map(|node| node.compound())
        .collect();
    placed.sort_unstable();
    placed
}

/// Text with no header, a header over no clip, and a clip padded one byte past the bound paste
/// nothing; one that fills it is a clip.
#[test]
fn text_that_is_no_clip_pastes_nothing() {
    assert!(Clip::parse("Denoise").is_none());
    assert!(Clip::parse(&format!("{HEADER}\nnot ron")).is_none());
    let mut fixture = DocumentFixture::default();
    let node = fixture.node_at(Vec2::ZERO);
    let mut text = clip_of(&fixture, node).to_text();
    text.extend(iter::repeat_n(' ', super::MAX_BYTES - text.len()));
    assert!(Clip::parse(&text).is_some());
    text.push(' ');
    assert!(Clip::parse(&text).is_none());
}

/// A copied instance pastes into another document with its compound and view; a second paste
/// reuses the definition it brought, as the digests match; once that document changes the
/// definition, a paste brings the copied one under a fresh id. The lock of its author travels with
/// it. A field no clip type holds makes the text no clip.
#[test]
fn a_paste_brings_its_compounds_by_digest() {
    let id = CompoundId::from_u128(1);
    let mut source = DocumentFixture::default();
    let instance = holder(&mut source, id);
    source.document.sides.get_mut(&id).unwrap().marks.locked = true;
    let text = clip_of(&source, instance).to_text();
    assert!(text.starts_with(HEADER));
    let variants = WithUnknownField::each_struct(&text);
    assert_eq!(
        variants.first().map(|variant| variant.line),
        Some(3),
        "the clip's own struct opens on line 2, under the header"
    );
    for variant in variants {
        assert!(
            Clip::parse(&variant.text).is_none(),
            "line {}",
            variant.line
        );
    }

    let mut other = DocumentFixture::default();
    let _ = other.plain_node();
    let DocumentFixture {
        document: target,
        library,
    } = other;
    let mut open = OpenDocument::over(target);
    let _ = paste(&mut open, &library, &text);
    let document = open.document();
    assert_eq!(
        document.graphs.compound(id),
        source.document.graphs.compound(id)
    );
    assert_eq!(
        document.view(GraphId::Compound(id)).node_placements,
        source.document.view(GraphId::Compound(id)).node_placements
    );
    assert_eq!(placed(document), [id]);
    assert_eq!(
        document.read_only(GraphId::Compound(id)),
        Some(ReadOnly::Locked)
    );

    let _ = paste(&mut open, &library, &text);
    assert_eq!(
        open.document().graphs.compounds().len(),
        1,
        "an equal digest reuses it"
    );
    assert_eq!(placed(open.document()), [id, id]);

    let inside = open
        .document()
        .graphs
        .graph(GraphId::Compound(id))
        .iter()
        .find(|node| node.boundary().is_none())
        .unwrap()
        .node_id;
    let mut queue = DocumentQueue::default();
    queue.push_compound(CompoundIntent::SetMark {
        id,
        to: Mark::Locked(false),
    });
    queue.push_graph(
        GraphId::Compound(id),
        GraphIntent::RenameNode {
            node_id: inside,
            to: "changed here".to_string(),
        },
    );
    let _ = open.drain_requests(&mut queue, &library);
    let _ = paste(&mut open, &library, &text);
    let document = open.document();
    assert_eq!(
        document.graphs.compounds().len(),
        2,
        "a changed one keeps its id"
    );
    let fresh = document
        .graphs
        .compounds()
        .map(|(held, _)| held)
        .find(|&held| held != id)
        .unwrap();
    assert_eq!(placed(document).iter().filter(|&&p| p == fresh).count(), 1);
    document.validate().unwrap();
}

/// A node whose func this library lacks is no edit the gate takes, so its paste lands nothing and
/// says why; a compound holding one comes in reconciled, the node kept inside it as a ghost node
/// that holds what the clip's manifest says it declared, and is counted.
#[test]
fn a_clip_naming_a_func_this_library_lacks() {
    use scenarium::{DetachReason, Unresolved};

    use crate::core::edit::error::{EditRefusal, MalformedIntent};

    let mut source = DocumentFixture::default();
    let node = source.node_at(Vec2::ZERO);
    let id = CompoundId::from_u128(1);
    let instance = holder(&mut source, id);
    let inside = source
        .document
        .graphs
        .compound(id)
        .unwrap()
        .graph
        .iter()
        .find(|node| node.boundary().is_none())
        .unwrap()
        .node_id;
    let copy = |item| {
        Clip::copy(
            &source.document,
            GraphId::Main,
            &source.library,
            &BTreeSet::from([ItemId::Node(item)]),
        )
        .expect("the selection holds a node")
    };
    let lacking = Library::default();

    let mut open = OpenDocument::over(Document::default());
    let report = paste(&mut open, &lacking, &copy(node).to_text());
    assert!(
        matches!(
            report.refused,
            Some(EditRefusal::Clip(MalformedIntent::UnresolvedNode { .. }))
        ),
        "{report:?}"
    );
    assert_eq!(open.document(), &Document::default());
    assert!(!open.can_undo());

    let report = paste(&mut open, &lacking, &copy(instance).to_text());
    assert_eq!(report.losses.entered_ghosts, 1);
    let document = open.document();
    assert_eq!(placed(document), [id]);
    let held = &document.graphs.compound(id).unwrap().graph;
    assert!(held.find(inside).is_none());
    let ghost = held.ghost_node(inside).expect("the node is kept");
    assert_eq!(
        ghost.reason,
        DetachReason::Unresolved(Unresolved::MissingFunc)
    );
    let saved = ghost
        .saved
        .as_ref()
        .expect("the clip's manifest says what it was");
    assert_eq!(
        (
            saved.name.as_str(),
            saved
                .inputs
                .iter()
                .map(|input| (input.id.get(), input.name.as_str()))
                .collect::<Vec<_>>(),
            saved.outputs.len(),
            saved.events.len(),
        ),
        ("plain", vec![(1, "a"), (2, "b"), (3, "c")], 1, 1)
    );
    document
        .validate()
        .expect("the paste leaves a valid document");
}

/// Text no copy makes is no clip: compounds that repeat an id, one that has none, a route through a
/// tie the clip lacks, wiring of a node it lacks, and a path that is relative, on a node, kept as a
/// ghost, inside a compound or as an interface input's default.
#[test]
fn a_clip_that_names_what_it_lacks_is_none() {
    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let instance = fixture.add_instance(id);
    let nodes = [0.0, 200.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
    let first = PortId::new(1);
    let wire = fixture.wire(
        OutputPort::new(nodes[0], first),
        InputPort::new(nodes[1], first),
    );
    let tie = fixture.tie(Vec2::ZERO, [wire]);
    let DocumentFixture { document, library } = fixture;
    let selection = [instance, nodes[0], nodes[1]].map(ItemId::Node).into();
    let clip = || Clip::copy(&document, GraphId::Main, &library, &selection).unwrap();
    let whole = clip().to_text();
    assert!(Clip::parse(&whole).is_some());
    // The route names the tie, once in the fragment's ties and once in the route.
    let held = ron::to_string(&tie).unwrap();
    assert_eq!(whole.matches(&held).count(), 2, "{whole}");
    let lost = ron::to_string(&TieId::from_u128(7)).unwrap();
    assert!(Clip::parse(&whole.replacen(&held, &lost, 1)).is_none());
    // The first place of a node's id is its own; each later one is an end of the wire or its route.
    for node in nodes {
        let held = ron::to_string(&node).unwrap();
        let lost = ron::to_string(&NodeId::from_u128(7)).unwrap();
        assert!(whole.matches(&held).count() > 1, "{whole}");
        assert!(Clip::parse(&whole.replacen(&held, &lost, 1)).is_none());
    }

    for (path, parses) in [("/data/a.fits", true), ("", true), ("a.fits", false)] {
        let value = || ConstValue::FsPath(path.to_owned());
        let on = InputPort::new(nodes[0], PortId::new(2));
        let mut live = document.clone();
        live.graphs
            .main_mut()
            .set_input_binding(on, Binding::Const(value()));
        let mut ghost = document.clone();
        let kept = GhostBinding::from(Binding::Const(value()));
        ghost
            .graphs
            .main_mut()
            .set_input_state(on, InputState::Ghost(kept));
        let mut inside = document.clone();
        let mut inner = Compound::new("inner", Interface::default());
        let node = inner
            .graph
            .add(document.graphs.main().find(nodes[0]).unwrap().clone());
        inner
            .graph
            .set_input_binding(InputPort::new(node, first), Binding::Const(value()));
        inside.graphs.put_compound(id, inner).unwrap();
        let mut default = document.clone();
        let input = InputDecl::optional("folder", DataType::Dir).default(value());
        let interface = Interface::new(Ports {
            inputs: vec![Numbered::new(first, input)],
            outputs: vec![],
        });
        default
            .graphs
            .put_compound(id, Compound::new("inner", interface))
            .unwrap();
        for (what, document) in [
            ("a constant", live),
            ("a ghost", ghost),
            ("inside", inside),
            ("a default", default),
        ] {
            let mut document = document;
            let view = GraphView::new(document.graphs.graph(GraphId::Compound(id)));
            document.sides.get_mut(&id).unwrap().view = view;
            let clip = Clip::copy(&document, GraphId::Main, &library, &selection).unwrap();
            let parsed = Clip::parse(&clip.to_text());
            assert_eq!(parsed.is_some(), parses, "{what} of {path:?}");
        }
    }
    let mut twice = clip();
    twice.carried.definitions.extend(clip().carried.definitions);
    assert!(Clip::parse(&twice.to_text()).is_none());
    let mut nil = clip();
    nil.carried.definitions[0].id = CompoundId::from_u128(0);
    assert!(Clip::parse(&nil.to_text()).is_none());
}

/// A clip carries the ghosts between the nodes it holds, a wire and a subscription, and the text
/// gives both back.
#[test]
fn a_clip_carries_the_ghosts_of_its_nodes() {
    let mut fixture = DocumentFixture::default();
    let [a, b] = [0.0, 200.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
    let port = PortId::new(1);
    let wire = GhostBinding::from(Binding::wire(a, port));
    let main = fixture.document.graphs.main_mut();
    main.set_input_state(InputPort::new(b, port), InputState::Ghost(wire));
    main.set_subscription_state(
        Subscription::new(EventPort::new(a, port), b),
        SubscriptionState::Ghost(GhostSubscription::default()),
    );
    let selection = BTreeSet::from([a, b].map(ItemId::Node));
    let DocumentFixture { document, library } = fixture;
    let clip = Clip::copy(&document, GraphId::Main, &library, &selection).unwrap();
    assert_eq!(clip.items(), selection);
    let text = clip.to_text();
    let mut open = OpenDocument::default();
    let _ = paste(&mut open, &library, &text);

    let main = open.document().graphs.main();
    assert_eq!(main.len(), 2);
    assert!(main.wiring().bindings().next().is_none());
    let (input, ghost) = main.ghost_wiring().bindings().next().unwrap();
    let (source, consumer) = (ghost.output().unwrap().node_id, input.node_id);
    assert_ne!(source, consumer);
    let subscriptions: Vec<Subscription> = main
        .ghost_wiring()
        .subscriptions()
        .map(|(subscription, _)| subscription)
        .collect();
    let expected = Subscription::new(EventPort::new(source, port), consumer);
    assert_eq!(subscriptions, [expected]);
}

/// A clip that lists a compound before the one it places pastes as the one a copy makes, and each
/// compound keeps its own lock.
#[test]
fn a_nested_clip_pastes_in_any_order() {
    let [outer, inner] = [1, 2].map(CompoundId::from_u128);
    let mut source = DocumentFixture::default();
    insert_compound(
        &mut source.document,
        inner,
        Compound::new("inner", Interface::default()),
    );
    let mut enclosing = Compound::new("outer", Interface::default());
    enclosing.graph.add(Node::instance(inner));
    insert_compound(&mut source.document, outer, enclosing);
    let instance = source.add_instance(outer);
    source.document.sides.get_mut(&inner).unwrap().marks.locked = true;
    let mut reversed = clip_of(&source, instance);
    let order = |clip: &Clip| {
        clip.carried
            .definitions
            .iter()
            .map(|held| held.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&reversed), [inner, outer]);
    reversed.carried.definitions.reverse();
    let mut open = OpenDocument::over(Document::default());
    let _ = paste(&mut open, &source.library, &reversed.to_text());
    let graphs = &open.document().graphs;
    for id in [outer, inner] {
        assert_eq!(graphs.compound(id), source.document.graphs.compound(id));
    }
    assert_eq!(placed(open.document()), [outer]);
    let locks = [outer, inner].map(|id| open.document().sides[&id].marks.locked);
    assert_eq!(locks, [false, true]);
}

/// A compound that writes a file, or leaves a path input with a default empty, is one definition
/// however often it is pasted. In its own document it keeps both inputs as they are; in another the
/// first paste takes the output path out and the default in, and the next finds that form.
#[test]
fn a_second_paste_finds_the_definition_the_first_brought() {
    use scenarium::{FileKindId, FileMode, FuncId, internals};

    let file = |mode| DataType::File {
        kind: FileKindId::from_u128(1),
        mode,
    };
    let model = ConstValue::FsPath("/models/here.onnx".to_owned());
    let writer = internals::stub_func(FuncId::unique(), "writer")
        .input(1, InputDecl::optional("write", file(FileMode::Save)))
        .input(
            2,
            InputDecl::optional("model", file(FileMode::Open)).default(model.clone()),
        )
        .build();
    let id = CompoundId::from_u128(1);
    let out = Binding::Const(ConstValue::FsPath("/data/out.tif".to_owned()));
    let mut source = DocumentFixture::default();
    source.library.add(writer.clone());
    let mut compound = Compound::new("export", Interface::default());
    let inside = compound.graph.add(Node::from(&writer));
    let [write, read] = [1, 2].map(|port| InputPort::new(inside, PortId::new(port)));
    compound.graph.set_input_binding(write, out.clone());
    insert_compound(&mut source.document, id, compound);
    let instance = source.add_instance(id);
    let text = clip_of(&source, instance).to_text();
    let library = source.library;

    let mut own = OpenDocument::over(source.document);
    let mut other = OpenDocument::default();
    let model = Binding::Const(model);
    for pastes in 1..=2 {
        for (open, instances, bindings) in [
            (&mut own, 1 + pastes, [Some(&out), None]),
            (&mut other, pastes, [None, Some(&model)]),
        ] {
            let report = paste(open, &library, &text);
            assert_eq!(report.losses.entered_ghosts, 0);
            let document = open.document();
            assert_eq!(placed(document), vec![id; instances]);
            assert_eq!(document.graphs.compounds().len(), 1);
            let wiring = document.graphs.graph(GraphId::Compound(id)).wiring();
            assert_eq!([write, read].map(|port| wiring.binding(port)), bindings);
        }
    }
}

/// A clip names each type its parts name as the document it was copied from calls it, one neither
/// build registers: on a compound's interface, and on a ghost port of a node with no compound beside
/// it.
#[test]
fn a_paste_learns_what_the_clip_calls_its_types() {
    use scenarium::{CustomTypeId, GhostSource, SavedPort, TypeNames, TypeRef};

    let mystery = DataType::Custom(CustomTypeId::from_u128(7));
    let names: TypeNames = [(TypeRef::of(mystery).unwrap(), "Mystery")]
        .into_iter()
        .collect();
    let learned = || {
        let mut fixture = DocumentFixture::default();
        let library = Library::default();
        fixture.document.graphs.learn_type_names(&names, &library);
        fixture
    };

    let mut on_interface = learned();
    let id = CompoundId::from_u128(1);
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(
            PortId::new(1),
            InputDecl::optional("in", mystery),
        )],
        outputs: vec![],
    });
    insert_compound(
        &mut on_interface.document,
        id,
        Compound::new("inner", interface),
    );
    let instance = on_interface.add_instance(id);

    let mut on_ghost = learned();
    let node = on_ghost.node_at(Vec2::ZERO);
    on_ghost.document.graphs.main_mut().set_input_state(
        InputPort::new(node, PortId::new(9)),
        InputState::Ghost(GhostBinding {
            input: Some(SavedPort {
                name: "gone".to_owned(),
                data_type: mystery,
            }),
            source: GhostSource::Const(ConstValue::Int(1)),
        }),
    );

    for (source, item) in [(on_interface, instance), (on_ghost, node)] {
        let text = clip_of(&source, item).to_text();
        let mut open = OpenDocument::default();
        let shown = |open: &OpenDocument| {
            let graphs = &open.document().graphs;
            graphs.type_name(&source.library, mystery).to_owned()
        };
        assert_eq!(shown(&open), "Unknown Type");
        let _ = paste(&mut open, &source.library, &text);
        assert_eq!(shown(&open), "Mystery");
    }
}

/// A paste puts the center of its nodes' places where it is asked, (50, 0) of two nodes at (0, 0)
/// and (100, 0), and steps by (32, 32) past each paste already there.
#[test]
fn a_paste_centers_its_nodes_and_steps_off_the_one_before() {
    let mut source = DocumentFixture::default();
    let nodes = [0.0, 100.0].map(|x| source.node_at(Vec2::new(x, 0.0)));
    let DocumentFixture { document, library } = source;
    let copy = || {
        let selection = nodes.map(ItemId::Node).into();
        Clip::copy(&document, GraphId::Main, &library, &selection).unwrap()
    };
    let mut open = OpenDocument::over(document.clone());
    for (x, y) in [(450.0, 300.0), (482.0, 332.0), (514.0, 364.0)] {
        let held: BTreeSet<NodeId> = placements(&open).into_keys().collect();
        let mut queue = DocumentQueue::default();
        let plan = copy().paste(
            open.document(),
            GraphId::Main,
            &library,
            Vec2::new(500.0, 300.0),
        );
        queue.push_plan(GraphId::Main, plan);
        let _facts = open.drain_requests(&mut queue, &library);
        let mut landed: Vec<Vec2> = placements(&open)
            .into_iter()
            .filter(|(node_id, _)| !held.contains(node_id))
            .map(|(_, placement)| placement.pos)
            .collect();
        landed.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(landed, [Vec2::new(x, y), Vec2::new(x + 100.0, y)]);
    }
}

fn placements(open: &OpenDocument) -> BTreeMap<NodeId, NodePlacement> {
    open.document().main_view.node_placements.clone()
}

/// A clip of a build whose funcs declared more lands with every wire, constant and subscription it
/// came with: what this library's ports hold is live, and the rest are ghosts under the names the
/// clip gives their ports, counted. A tie on a wire that became a ghost stays on it, and a ghost
/// the clip brought is not counted.
#[test]
fn a_paste_keeps_what_its_ports_no_longer_hold_as_ghosts() {
    use scenarium::{EventDecl, FuncId, GhostSource, OutputDecl, SavedEvent, SavedPort, internals};

    let func = FuncId::unique();
    let unused = internals::stub_func(FuncId::unique(), "unused").build();
    let declared = |ports: u32| {
        let input = |name| InputDecl::optional(name, DataType::Int);
        let output = |name| OutputDecl::new(name, DataType::Int);
        let mut builder = internals::stub_func(func, "level")
            .input(1, input("in"))
            .output(1, output("out"));
        if ports > 1 {
            builder = builder
                .input(2, input("old in"))
                .input(3, input("gain"))
                .output(2, output("old out"))
                .event(1, EventDecl::new("tick"), internals::stub_event());
        }
        builder.build()
    };
    let mut source = DocumentFixture::default();
    source.library.add(declared(3));
    source.library.add(unused.clone());
    source.add(&unused);
    let [a, b] = [(); 2].map(|()| source.add(&declared(3)));
    let output = |node, port| OutputPort::new(node, PortId::new(port));
    let input = |node, port| InputPort::new(node, PortId::new(port));
    let held = source.wire(output(a, 1), input(b, 1));
    let lost = source.wire(output(a, 2), input(b, 2));
    let tie = source.tie(Vec2::ZERO, [held, lost]);
    let main = source.document.graphs.main_mut();
    main.set_input_binding(input(a, 3), Binding::Const(ConstValue::Int(7)));
    main.set_subscription_state(
        Subscription::new(EventPort::new(a, PortId::new(1)), b),
        SubscriptionState::Live,
    );
    main.set_input_state(
        input(b, 9),
        InputState::Ghost(GhostBinding::from(Binding::Const(ConstValue::Int(1)))),
    );
    let selection = BTreeSet::from([a, b].map(ItemId::Node));
    let clip = Clip::copy(&source.document, GraphId::Main, &source.library, &selection).unwrap();
    let named: Vec<FuncId> = clip.carried.manifest.iter().map(|(id, _)| id).collect();
    assert_eq!(named, [func], "what the clip names, and no more");
    assert!(clip.items().contains(&ItemId::Tie(tie)));

    let mut library = Library::default();
    library.add(declared(1));
    let mut open = OpenDocument::default();
    let report = paste(&mut open, &library, &clip.to_text());
    assert_eq!(report.losses.entered_ghosts, 3);
    let document = open.document();
    document.validate().unwrap();
    let main = document.graphs.main();
    let (read, source) = main.wiring().wires().next().expect("the wire both hold");
    let (new_a, new_b) = (source.node_id, read.node_id);
    assert_eq!((source, read), (output(new_a, 1), input(new_b, 1)));
    assert_eq!(main.wiring().bindings().len(), 1);
    assert_eq!(main.wiring().subscriptions().len(), 0);
    let saved = |name: &str| {
        Some(SavedPort {
            name: name.to_owned(),
            data_type: DataType::Int,
        })
    };
    assert_eq!(
        main.input_state(input(new_b, 2)),
        InputState::Ghost(GhostBinding {
            input: saved("old in"),
            source: GhostSource::Wire {
                output: output(new_a, 2),
                saved: saved("old out"),
            },
        })
    );
    assert_eq!(
        main.input_state(input(new_a, 3)),
        InputState::Ghost(GhostBinding {
            input: saved("gain"),
            source: GhostSource::Const(ConstValue::Int(7)),
        })
    );
    assert!(matches!(
        main.input_state(input(new_b, 9)),
        InputState::Ghost(_)
    ));
    let subscription = Subscription::new(EventPort::new(new_a, PortId::new(1)), new_b);
    assert_eq!(
        main.subscription_state(subscription),
        SubscriptionState::Ghost(GhostSubscription {
            event: Some(SavedEvent {
                name: "tick".to_owned(),
            }),
            trigger: None,
        })
    );
    let view = &document.main_view;
    assert_eq!(view.ties.len(), 1);
    assert_eq!(view.routes.len(), 2, "a tie holds its ghost wire");
}

/// A clip whose wires close a loop, as only a text from outside can hold, lands the one that closes
/// it as a ghost.
#[test]
fn a_pasted_loop_is_held_open_by_a_ghost() {
    let mut fixture = DocumentFixture::default();
    let [a, b] = [0.0, 200.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
    let port = PortId::new(1);
    fixture.wire(OutputPort::new(a, port), InputPort::new(b, port));
    fixture
        .document
        .graphs
        .main_mut()
        .set_input_binding(InputPort::new(a, port), Binding::wire(b, port));
    let selection = BTreeSet::from([a, b].map(ItemId::Node));
    let DocumentFixture { document, library } = fixture;
    let clip = Clip::copy(&document, GraphId::Main, &library, &selection).unwrap();
    let mut open = OpenDocument::default();
    let report = paste(&mut open, &library, &clip.to_text());
    assert_eq!(report.losses.entered_ghosts, 1);
    let main = open.document().graphs.main();
    assert_eq!(main.wiring().wires().count(), 1);
    assert_eq!(main.ghost_wiring().wires().count(), 1);
    open.document().graphs.validate_with(&library).unwrap();
}
