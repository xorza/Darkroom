//! Every request a document takes, through [`OpenDocument`] and back: applied, the camera moved,
//! undone, brought forward and redone.

use std::collections::BTreeSet;
use std::rc::Rc;

use glam::Vec2;
use scenarium::{
    Binding, CacheMode, Compound, CompoundId, ConstValue, DataType, EventPort, GhostBinding,
    GhostSubscription, GraphId, InputDecl, InputPort, InputState, Interface, Keep, Library,
    Manifest, Node, NodeId, NodeRemap, Numbered, OutputDecl, OutputPort, PlacementRejection,
    PortId, Ports, Subscription, SubscriptionState, TypeNames,
};

use crate::core::clip::Clip;
use crate::core::document::Document;
use crate::core::document::compound_side::{CompoundSide, ReadOnly};
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::route::Route;
use crate::core::document::sync_state::DefinitionDigest;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::viewport::Viewport;
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::bring_in::Carried;
use crate::core::edit::collapse::{collapse, expand};
use crate::core::edit::compound_intent::{CompoundIntent, NewCompound, Update};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::edit_facts::EditFacts;
use crate::core::edit::error::EditRefusal;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::core::edit::make_unique::MakeUnique;
use crate::core::edit::plan::Plan;
use crate::core::edit::port_edit::PortEdit;
use crate::core::open_document::OpenDocument;

const HELD: CompoundId = CompoundId::from_u128(1);
const LEAF: CompoundId = CompoundId::from_u128(2);
const UNUSED: CompoundId = CompoundId::from_u128(3);
const FIRST: PortId = PortId::new(1);
const SECOND: PortId = PortId::new(2);

/// What each request of the table is raised on: `src → instance → dst` in the main graph, with a
/// tied wire `src → dst.2`; `HELD` in the instance, `Inputs → a → b → Outputs` with `a → b` tied
/// and a `leaf` instance beside them; and a compound nothing places.
#[derive(Debug)]
struct Scene {
    open: OpenDocument,
    library: Library,
    src: NodeId,
    dst: NodeId,
    instance: NodeId,
    tie: TieId,
    tied: WireKey,
    a: NodeId,
    b: NodeId,
    leaf: NodeId,
    /// A subscription of `dst`'s event the scene holds.
    heard: Subscription,
}

fn data_ports() -> Interface {
    Interface::new(Ports {
        inputs: vec![Numbered::new(
            FIRST,
            InputDecl::optional("in", DataType::Int),
        )],
        outputs: vec![Numbered::new(FIRST, OutputDecl::new("out", DataType::Int))],
    })
}

fn wire(from: NodeId, to: NodeId) -> (InputPort, Binding) {
    (InputPort::new(to, FIRST), Binding::wire(from, FIRST))
}

impl Scene {
    fn new() -> Self {
        let mut fixture = DocumentFixture::default();
        let document = &mut fixture.document;
        insert_compound(document, LEAF, Compound::new("Leaf", Interface::default()));
        insert_compound(document, UNUSED, Compound::new("Unused", data_ports()));

        let mut held = Compound::new("Held", data_ports());
        let [a, b] = [(); 2].map(|()| held.graph.add(fixture.plain_node()));
        let leaf = held.graph.add(Node::instance(LEAF));
        let [inputs, outputs] = [held.graph.inputs_node(), held.graph.outputs_node()];
        for (input, binding) in [wire(inputs, a), wire(a, b), wire(b, outputs)] {
            held.graph.set_input_binding(input, binding);
        }
        insert_compound(&mut fixture.document, HELD, held);
        let view = &mut fixture.document.sides.get_mut(&HELD).unwrap().view;
        let inner_tie = TieId::from_u128(9);
        let at = Tie {
            pos: Vec2::new(5.0, 5.0),
            angle: TieAngle::Auto,
        };
        view.ties.insert(inner_tie, at);
        let inner = WireKey::Data(DataWire {
            output: OutputPort::new(a, FIRST),
            input: InputPort::new(b, FIRST),
        });
        view.routes.insert(inner, Route::new([inner_tie]));
        view.selected = [a, b].map(ItemId::Node).into();

        let src = fixture.node_at(Vec2::ZERO);
        let instance = fixture.add_instance(HELD);
        let dst = fixture.node_at(Vec2::new(900.0, 0.0));
        for (from, to) in [(src, instance), (instance, dst)] {
            fixture.wire(OutputPort::new(from, FIRST), InputPort::new(to, FIRST));
        }
        let tied = fixture.wire(OutputPort::new(src, FIRST), InputPort::new(dst, SECOND));
        let tie = fixture.tie(Vec2::new(300.0, 90.0), [tied]);
        let idle = fixture.node_at(Vec2::new(900.0, 400.0));
        let heard = Subscription::new(EventPort::new(dst, FIRST), idle);
        fixture.subscribe(heard.event, idle);
        fixture.document.main_view.selected = BTreeSet::from([src, dst].map(ItemId::Node));
        let DocumentFixture { document, library } = fixture;
        document.validate().unwrap();
        Self {
            open: OpenDocument::over(document),
            library,
            src,
            dst,
            instance,
            tie,
            tied,
            a,
            b,
            leaf,
            heard,
        }
    }

    fn document(&self) -> &Document {
        self.open.document()
    }

    fn drain(&mut self, raise: impl FnOnce(&mut DocumentQueue)) -> EditFacts {
        let mut queue = DocumentQueue::default();
        raise(&mut queue);
        self.open.drain_requests(&mut queue, &self.library)
    }

    fn duplicate(&self, graph: GraphId) -> Plan {
        let mut next = 1_u128 << 100;
        let copies = GraphIntent::duplicate(
            self.document(),
            graph,
            &self.library,
            IncomingWires::Drop,
            || {
                next += 1;
                next
            },
        );
        let mut plan = Plan::default();
        plan.graph(graph, copies);
        plan
    }

    fn collapse(&self, graph: GraphId) -> Plan {
        let selection = &self.document().view(graph).selected;
        let selection = match graph {
            GraphId::Main => &BTreeSet::from([ItemId::Node(self.src)]),
            GraphId::Compound(_) => selection,
        };
        collapse(self.document(), graph, &self.library, selection)
            .expect("the selection holds a node")
            .expect("nothing crosses it that a port cannot carry")
    }

    fn paste(&self, graph: GraphId) -> Clip {
        let selection = BTreeSet::from([ItemId::Node(self.instance), ItemId::Node(self.dst)]);
        let selection = match graph {
            GraphId::Main => &selection,
            GraphId::Compound(_) => &self.document().view(graph).selected,
        };
        Clip::copy(self.document(), graph, &self.library, selection)
            .expect("the selection holds a node")
    }

    /// An output wire dropped on the `Outputs` node of `HELD`: a new port, wired.
    fn expose(&self) -> Plan {
        let held = self.document().graphs.compound(HELD).unwrap();
        let interface = &held.decl.interface;
        let edit = PortEdit::AddOutput {
            port: SECOND,
            decl: OutputDecl::new("exposed", DataType::Int),
        };
        let mut plan = Plan::default();
        plan.compound(CompoundIntent::SetInterface {
            id: HELD,
            to: Box::new(edit.apply(interface, &self.library)),
        });
        let exposed = InputPort::new(held.graph.outputs_node(), SECOND);
        let wire = GraphIntent::set_input(exposed, Binding::wire(self.a, FIRST));
        plan.graph(GraphId::Compound(HELD), [wire]);
        plan
    }

    /// The library's `HELD`, with `b` gone and its output fed by `a`.
    fn update(&self) -> CompoundIntent {
        let mut compound = Compound::from(self.document().graphs.compound(HELD).unwrap());
        compound.graph.detach_node(self.b);
        let output = InputPort::new(compound.graph.outputs_node(), FIRST);
        compound
            .graph
            .set_input_binding(output, Binding::wire(self.a, FIRST));
        let mut view = self.document().sides[&HELD].view.clone();
        view.node_placements.remove(&self.b);
        view.ties.clear();
        view.routes.clear();
        view.selected = BTreeSet::from([ItemId::Node(self.leaf)]);
        let leaf = Compound::from(self.document().graphs.compound(LEAF).unwrap());
        let carried = |id, compound: Compound, view| Carried {
            id,
            compound,
            view,
            library: Some(DefinitionDigest::of(&self.document().graphs, id)),
            locked: false,
        };
        CompoundIntent::Update(Box::new(Update {
            id: HELD,
            carried: vec![
                carried(LEAF, leaf, self.document().sides[&LEAF].view.clone()),
                carried(HELD, compound, view),
            ],
            manifest: Manifest::default(),
        }))
    }
}

/// `document` with what no undo restores left out: each graph's camera, the instance a pane shows
/// it through, the panes, and which graph and preview are the active ones.
fn without_navigation(document: &Document) -> Document {
    let mut document = document.clone();
    document.main_view.viewport = Viewport::default();
    for side in document.sides.values_mut() {
        side.view.viewport = Viewport::default();
        side.through = None;
    }
    document.layout = Document::default().layout;
    document.activate(GraphId::Main);
    document.active_preview = None;
    document
}

/// The place of an intent's variant in the table: a new variant fails to compile here, and the
/// table's own count then asks for its row.
const fn graph_variant(intent: &GraphIntent) -> usize {
    match intent {
        GraphIntent::AddNode { .. } => 0,
        GraphIntent::RemoveNode { .. } => 1,
        GraphIntent::ReplaceNode { .. } => 2,
        GraphIntent::MoveSelection { .. } => 3,
        GraphIntent::RenameNode { .. } => 4,
        GraphIntent::SetInput { .. } => 5,
        GraphIntent::KeepInput { .. } => 6,
        GraphIntent::SetSelection { .. } => 7,
        GraphIntent::Raise { .. } => 8,
        GraphIntent::SetNodeProperty { .. } => 9,
        // It records no step: every row moves the camera between its edit and its undo.
        GraphIntent::SetViewport { .. } => 10,
        GraphIntent::SetSubscription { .. } => 11,
        GraphIntent::KeepSubscription { .. } => 12,
        GraphIntent::TieWires { .. } => 13,
        GraphIntent::JoinTie { .. } => 14,
        GraphIntent::RemoveTie { .. } => 15,
        GraphIntent::SetTieAngle { .. } => 16,
        GraphIntent::ReleaseWire { .. } => 17,
    }
}

const GRAPH_VARIANTS: usize = 18;

/// [`graph_variant`] for the edits of the set of graphs.
const fn compound_variant(intent: &CompoundIntent) -> usize {
    match intent {
        CompoundIntent::Add(_) => 0,
        CompoundIntent::Remove { .. } => 1,
        CompoundIntent::SetInterface { .. } => 2,
        CompoundIntent::Rename { .. } => 3,
        CompoundIntent::SetShared { .. } => 4,
        CompoundIntent::Update(_) => 5,
        CompoundIntent::Synced { .. } => 6,
        CompoundIntent::SetFollows { .. } => 7,
        CompoundIntent::SetLocked { .. } => 8,
    }
}

const COMPOUND_VARIANTS: usize = 9;

fn graph_rows(scene: &Scene) -> Vec<GraphIntent> {
    let Scene {
        src,
        dst,
        instance,
        tie,
        tied,
        heard,
        ..
    } = *scene;
    let document = scene.document();
    let plain = document.graphs.main().find(src).unwrap().clone();
    let subscription = Subscription::new(EventPort::new(src, FIRST), dst);
    let wired = |from, to| {
        WireKey::Data(DataWire {
            output: OutputPort::new(from, FIRST),
            input: InputPort::new(to, FIRST),
        })
    };
    let insert = |wire| RouteInsert { wire, at: 0 };
    vec![
        GraphIntent::add_node(Vec2::new(7.0, 8.0), NodeId::from_u128(50), plain.clone()),
        GraphIntent::RemoveNode { node_id: src },
        GraphIntent::ReplaceNode {
            node_id: instance,
            with: plain,
            remap: NodeRemap::default(),
        },
        GraphIntent::MoveSelection {
            members: Rc::from([DragStart {
                item: ItemId::Node(src),
                pos: Vec2::ZERO,
            }]),
            offset: Vec2::new(3.0, 4.0),
        },
        GraphIntent::RenameNode {
            node_id: src,
            to: "source".to_owned(),
        },
        GraphIntent::set_input(InputPort::new(dst, SECOND), None),
        GraphIntent::KeepInput {
            input: InputPort::new(src, SECOND),
            to: InputState::Ghost(GhostBinding::from(Binding::Const(ConstValue::Int(5)))),
        },
        GraphIntent::clear_selection(),
        GraphIntent::Raise { node_id: src },
        GraphIntent::SetNodeProperty {
            node_id: src,
            to: NodeProperty::Disabled(true),
        },
        GraphIntent::SetSubscription {
            subscription,
            to: true,
        },
        GraphIntent::KeepSubscription {
            subscription,
            to: SubscriptionState::Ghost(GhostSubscription::default()),
        },
        GraphIntent::TieWires {
            tie: TieId::from_u128(60),
            pos: Vec2::ZERO,
            wires: vec![insert(wired(src, instance)), insert(wired(instance, dst))],
        },
        GraphIntent::JoinTie {
            tie,
            wires: vec![insert(wired(src, instance))],
        },
        GraphIntent::RemoveTie { tie },
        GraphIntent::SetTieAngle {
            tie,
            angle: TieAngle::Pinned(0.5),
        },
        GraphIntent::ReleaseWire { tie, wire: tied },
        GraphIntent::SetSubscription {
            subscription: heard,
            to: false,
        },
        GraphIntent::set_input(
            InputPort::new(dst, PortId::new(3)),
            Binding::wire(instance, FIRST),
        ),
        GraphIntent::SetSelection {
            to: BTreeSet::from([ItemId::Node(instance)]),
        },
        GraphIntent::SetNodeProperty {
            node_id: src,
            to: NodeProperty::RuntimeCache(CacheMode {
                ram: Keep::Never,
                disk: true,
            }),
        },
    ]
}

fn compound_rows(scene: &Scene) -> Vec<CompoundIntent> {
    let document = scene.document();
    let new = Compound::new("New", Interface::default());
    let side = CompoundSide::new(&new.graph);
    vec![
        CompoundIntent::Add(Box::new(NewCompound {
            id: CompoundId::from_u128(70),
            compound: new,
            side,
            library: Some(DefinitionDigest::of(&document.graphs, HELD)),
            type_names: TypeNames::default(),
        })),
        CompoundIntent::Remove { id: UNUSED },
        CompoundIntent::SetInterface {
            id: HELD,
            to: Box::default(),
        },
        CompoundIntent::Rename {
            id: HELD,
            to: "Renamed".to_owned(),
        },
        CompoundIntent::SetShared {
            id: HELD,
            shared: true,
        },
        scene.update(),
        CompoundIntent::Synced {
            id: HELD,
            library: DefinitionDigest::of(&document.graphs, HELD),
        },
        CompoundIntent::SetFollows {
            id: HELD,
            follows: true,
        },
        CompoundIntent::SetLocked {
            id: HELD,
            locked: true,
        },
    ]
}

/// The plans of the main graph, or of the compound `HELD`, each with its name.
fn plans(scene: &Scene, graph: GraphId) -> Vec<(&'static str, Plan)> {
    let placing = match graph {
        GraphId::Main => scene.instance,
        GraphId::Compound(_) => scene.leaf,
    };
    let document = scene.document();
    let pasted = scene
        .paste(graph)
        .paste(document, GraphId::Main, &scene.library, Vec2::ONE)
        .expect("the clip fits the document it was copied from");
    let mut paste = Plan::default();
    paste.graph(graph, pasted.graph_edits().map(|(_, edit)| edit.clone()));
    vec![
        ("duplicate", scene.duplicate(graph)),
        ("collapse", scene.collapse(graph)),
        ("expand", expand(document, graph, &scene.library, placing)),
        (
            "make unique",
            MakeUnique::plan(document, graph, &[placing]).unwrap().plan,
        ),
        ("paste", paste),
    ]
}

/// Raise one row's request on a fresh scene, move every camera, and walk it back and forth: the
/// undo gives the document before it and the redo the one after, but for navigation.
#[track_caller]
fn round_trip(what: &str, raise: impl FnOnce(&mut DocumentQueue), scene: &mut Scene) {
    let before = scene.document().clone();
    let facts = scene.drain(raise);
    assert_eq!(facts.refused, None, "{what} lands");
    let after = scene.document().clone();
    assert_ne!(
        without_navigation(&after),
        without_navigation(&before),
        "{what} changes the document"
    );
    after.validate().unwrap();
    after.graphs.validate_with(&scene.library).unwrap();

    let moved = Viewport {
        pan: Vec2::new(10.0, 20.0),
        zoom: 2.0,
    };
    let graphs: Vec<GraphId> = after.graphs.graphs().map(|(graph, _)| graph).collect();
    let _ = scene.drain(|queue| {
        for graph in graphs {
            queue.push_graph(graph, GraphIntent::SetViewport { to: moved });
        }
    });
    for (step, expected) in [("undo", &before), ("redo", &after), ("undo", &before)] {
        let facts = match step {
            "undo" => scene.open.undo(),
            _ => scene.open.redo(),
        };
        let _ = scene.open.bring_forward(facts.touched);
        assert_eq!(
            without_navigation(scene.document()),
            without_navigation(expected),
            "{what}: the {step}"
        );
        scene.document().validate().unwrap();
        assert_eq!(scene.document().main_view.viewport, moved, "{what}: {step}");
    }
    assert!(!scene.open.can_undo(), "{what} is one entry");
}

/// Each request that edits goes through and back, a row per variant of both intents and per plan.
#[test]
fn every_edit_undoes_and_redoes_the_whole_document() {
    let mut covered = [false; GRAPH_VARIANTS];
    covered[graph_variant(&GraphIntent::SetViewport {
        to: Viewport::default(),
    })] = true;
    let scene = Scene::new();
    for idx in 0..graph_rows(&scene).len() {
        let mut scene = Scene::new();
        let intent = graph_rows(&scene).swap_remove(idx);
        covered[graph_variant(&intent)] = true;
        let what = format!("{intent:?}");
        round_trip(
            &what,
            |queue| queue.push_graph(GraphId::Main, intent),
            &mut scene,
        );
    }
    assert_eq!(covered, [true; GRAPH_VARIANTS], "each variant has a row");

    let mut covered = [false; COMPOUND_VARIANTS];
    for idx in 0..compound_rows(&scene).len() {
        let mut scene = Scene::new();
        let intent = compound_rows(&scene).swap_remove(idx);
        covered[compound_variant(&intent)] = true;
        let what = format!("compound edit {}", compound_variant(&intent));
        round_trip(&what, |queue| queue.push_compound(intent), &mut scene);
    }
    assert_eq!(covered, [true; COMPOUND_VARIANTS], "each variant has a row");

    for graph in [GraphId::Main, GraphId::Compound(HELD)] {
        for idx in 0..plans(&scene, graph).len() {
            let mut scene = Scene::new();
            let (what, plan) = plans(&scene, graph).swap_remove(idx);
            let what = format!("{what} in {graph:?}");
            round_trip(&what, |queue| queue.push_plan(graph, plan), &mut scene);
        }
    }
    let mut scene = Scene::new();
    let plan = scene.expose();
    let raise = |queue: &mut DocumentQueue| queue.push_plan(GraphId::Compound(HELD), plan);
    round_trip("an exposed port", raise, &mut scene);
}

/// A plan of a graph that takes no edit changes nothing at all, the selection included, records no
/// entry, and hands back the reason: in a locked compound and in a followed one.
#[test]
fn a_plan_of_a_read_only_graph_leaves_the_document_as_it_was() {
    let graph = GraphId::Compound(HELD);
    let scene = Scene::new();
    let count = plans(&scene, graph).len();
    for why in [ReadOnly::Locked, ReadOnly::Follows] {
        for idx in 0..=count {
            let mut scene = Scene::new();
            let mut rows = plans(&scene, graph);
            rows.push(("an exposed port", scene.expose()));
            let (what, plan) = rows.swap_remove(idx);
            let document = scene.open.document_mut();
            let side = document.sides.get_mut(&HELD).unwrap();
            side.locked = why == ReadOnly::Locked;
            side.follows = why == ReadOnly::Follows;
            document.activate(graph);
            let before = document.clone();
            let facts = scene.drain(|queue| queue.push_plan(graph, plan));
            assert_eq!(
                facts,
                EditFacts {
                    refused: Some(EditRefusal::ReadOnly { why }),
                    ..EditFacts::NONE
                },
                "{what}, {why:?}"
            );
            assert_eq!(*scene.document(), before, "{what}, {why:?}");
            assert!(!scene.open.can_undo(), "{what}, {why:?}");
        }
    }
}

/// Two nodes joined by a tied wire copy as two nodes, their wire, their tie and the selection.
#[test]
fn a_duplicate_of_tied_nodes_holds_one_edit_for_each_of_them() {
    let scene = Scene::new();
    let plan = scene.duplicate(GraphId::Compound(HELD));
    let mut counts = [0; GRAPH_VARIANTS];
    for (_, intent) in plan.graph_edits() {
        counts[graph_variant(intent)] += 1;
    }
    let mut expected = [0; GRAPH_VARIANTS];
    let any = graph_rows(&scene);
    for (intent, count) in any
        .iter()
        .zip([2, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0])
    {
        expected[graph_variant(intent)] = count;
    }
    assert_eq!(counts, expected, "2 nodes, 1 wire, 1 selection, 1 tie");
}

/// Collapsing an instance at the nesting limit nests one level more than a graph may: seven
/// compounds in a chain over a func and the main graph make 8 levels, and the collapse 9. The
/// removals and the compound that came first are taken back, an open tab with them.
#[test]
fn a_collapse_past_the_nesting_limit_takes_every_edit_back() {
    let mut fixture = DocumentFixture::default();
    let chain: Vec<CompoundId> = (1..=7).map(CompoundId::from_u128).collect();
    let mut inner = fixture.plain_node();
    for &id in chain.iter().rev() {
        let mut compound = Compound::new(format!("Level {id:?}"), Interface::default());
        compound.graph.add(inner);
        insert_compound(&mut fixture.document, id, compound);
        inner = Node::instance(id);
    }
    let instance = fixture.add_instance(chain[0]);
    let tab = TabRef::Graph(GraphId::Compound(chain[3]));
    let DocumentFixture { document, library } = fixture.with_tab(tab);
    document.graphs.validate_with(&library).unwrap();
    let mut open = OpenDocument::over(document);
    let before = open.document().clone();

    let selection = BTreeSet::from([ItemId::Node(instance)]);
    let plan = collapse(open.document(), GraphId::Main, &library, &selection)
        .unwrap()
        .unwrap();
    let mut queue = DocumentQueue::default();
    queue.push_plan(GraphId::Main, plan);
    let facts = open.drain_requests(&mut queue, &library);
    assert_eq!(
        facts.refused,
        Some(EditRefusal::Placement(PlacementRejection::TooDeep {
            graph: GraphId::Main,
            levels: 9
        }))
    );
    let after = open.document();
    assert!(after.layout.all_tabs().any(|open| open == tab));
    assert_eq!(*after, before);
    assert!(!open.can_undo());
}

/// An update keeps the camera and what of the selection the new definition still places, through
/// its undo and redo too.
#[test]
fn an_update_keeps_the_camera_and_the_selection_it_still_holds() {
    let mut scene = Scene::new();
    let viewport = Viewport {
        pan: Vec2::new(10.0, 20.0),
        zoom: 2.0,
    };
    let _ = scene.drain(|queue| {
        queue.push_graph(
            GraphId::Compound(HELD),
            GraphIntent::SetViewport { to: viewport },
        );
    });
    let update = scene.update();
    let (a, b) = (scene.a, scene.b);
    let _ = scene.drain(|queue| queue.push_compound(update));
    let view = |scene: &Scene| scene.document().sides[&HELD].view.clone();
    let selected = |nodes: &[NodeId]| -> BTreeSet<ItemId> {
        nodes.iter().copied().map(ItemId::Node).collect()
    };
    let updated = view(&scene);
    assert_eq!(updated.viewport, viewport);
    assert_eq!(updated.selected, selected(&[a]), "b went");
    let _ = scene.open.undo();
    assert_eq!(view(&scene).viewport, viewport);
    assert_eq!(view(&scene).selected, selected(&[a, b]));
    let _ = scene.open.redo();
    assert_eq!(view(&scene), updated);
}
