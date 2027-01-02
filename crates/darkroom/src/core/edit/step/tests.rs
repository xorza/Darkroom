//! The per-step predicates the undo history and the frame pipeline read off a step, swept over
//! one representative of every kind, and the fold of a held gesture on the kinds that fold.

use std::collections::BTreeSet;

use glam::Vec2;
use scenarium::{
    Binding, CacheMode, Compound, CompoundId, ConstValue, DataType, EventPort, GraphId, InputDecl,
    InputPort, Interface, NodeId, Numbered, OutputPort, PortId, Ports, RefusedFate, Subscription,
};

use crate::core::document::compound_side::CompoundSide;
use crate::core::document::compound_side::SideMarks;
use crate::core::document::graph_view::GraphView;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::tie::TieId;
use crate::core::document::touched::Touched;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::core::edit::step::change::Change;
use crate::core::edit::step::set_compound::SetCompound;
use crate::core::edit::step::set_compound_name::SetCompoundName;
use crate::core::edit::step::set_definition::SetDefinition;
use crate::core::edit::step::set_interface::SetInterface;
use crate::core::edit::step::set_side::SetSide;
use crate::core::edit::step::undo_step::UndoStep;
use crate::core::edit::step_facts::{Reach, StepFacts};

/// An interface edit that removes the compound's one input, on which an instance in the main
/// graph holds a constant: the edit drops it.
fn interface_port_removal() -> UndoStep {
    let port = PortId::new(1);
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(port, InputDecl::optional("a", DataType::Int))],
        outputs: vec![],
    });
    let id = CompoundId::from_u128(9);
    let mut fixture = DocumentFixture::default();
    insert_compound(&mut fixture.document, id, Compound::new("inner", interface));
    let instance = fixture.add_instance(id);
    fixture.document.graphs.main_mut().set_input_binding(
        InputPort::new(instance, port),
        Binding::Const(ConstValue::Int(3)),
    );
    UndoStep::Interface(Box::new(SetInterface::plan(
        &fixture.document,
        id,
        Interface::default(),
        &fixture.library,
        RefusedFate::Drop,
    )))
}

/// A document with one of each thing a graph edit writes: two nodes, `a` into `b` through a wire
/// that runs through `tie`, and a ghost node.
#[derive(Debug)]
struct Edited {
    fixture: DocumentFixture,
    a: NodeId,
    b: NodeId,
    ghost: NodeId,
    tie: TieId,
}

impl Edited {
    fn new() -> Self {
        let mut fixture = DocumentFixture::default();
        let [a, b] = [0.0, 200.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
        let wire = fixture.wire(
            OutputPort::new(a, PortId::new(1)),
            InputPort::new(b, PortId::new(1)),
        );
        let tie = fixture.tie(Vec2::new(100.0, 0.0), [wire]);
        let ghost = fixture.ghost_node_at(Vec2::ZERO);
        Self {
            fixture,
            a,
            b,
            ghost,
            tie,
        }
    }

    /// The step `intent` lands as.
    fn step(&mut self, intent: GraphIntent) -> UndoStep {
        intent
            .commit_one(&mut self.fixture.document, &self.fixture.library)
            .unwrap()
            .expect("the edit changes the document")
    }
}

fn drag(item: impl Into<ItemId>, to: Vec2) -> GraphIntent {
    let item = item.into();
    GraphIntent::MoveSelection {
        members: [DragStart { item, pos: to }].into(),
        offset: Vec2::ZERO,
    }
}

/// The frame-cost questions, over one representative of every kind, so a wrong answer shows up
/// here rather than as a save prompt that never fires, or a drag that compiles each frame:
///
/// - **Navigation**: a selection and a stacking change no saved content.
/// - **Layout**: a move and a tie change what no digest reads.
/// - **Definition**: a name and a side are all that a digest reads and a run does not.
///
/// The cases are matched against every variant, so a new kind does not compile until it has one
/// here. An edit of a graph answers by what its patch holds, in the test after this.
#[test]
fn every_kind_answers_the_frame_questions() {
    // (what, step, facts)
    let cases = [
        (
            "graph edit",
            {
                let mut edited = Edited::new();
                let raised = GraphIntent::Raise { node_id: edited.a };
                edited.step(raised)
            },
            StepFacts {
                reach: Reach::Navigation,
                touched: Touched::Graph(GraphId::Main),
            },
        ),
        (
            "compound insertion",
            UndoStep::Compound(Box::new(SetCompound::insertion(
                CompoundId::from_u128(9),
                Compound::new("inner", Interface::default()),
                CompoundSide::new(&Compound::new("inner", Interface::default()).graph),
            ))),
            StepFacts {
                reach: Reach::Program,
                touched: Touched::Graph(GraphId::Compound(CompoundId::from_u128(9))),
            },
        ),
        (
            "definition updated",
            UndoStep::Definition(Box::new(SetDefinition {
                id: CompoundId::from_u128(9),
                definition: Change {
                    from: Compound::new("before", Interface::default()),
                    to: Compound::new("after", Interface::default()),
                },
                view: Change {
                    from: GraphView::default(),
                    to: GraphView::default(),
                },
            })),
            StepFacts {
                reach: Reach::Program,
                touched: Touched::Graph(GraphId::Compound(CompoundId::from_u128(9))),
            },
        ),
        (
            "compound marked shared",
            UndoStep::Side(SetSide {
                id: CompoundId::from_u128(9),
                marks: Change {
                    from: SideMarks::default(),
                    to: SideMarks {
                        shared: true,
                        ..SideMarks::default()
                    },
                },
            }),
            StepFacts {
                reach: Reach::Definition,
                touched: Touched::Graph(GraphId::Compound(CompoundId::from_u128(9))),
            },
        ),
        (
            "compound renamed",
            UndoStep::CompoundName(SetCompoundName {
                id: CompoundId::from_u128(9),
                name: Change {
                    from: "Denoise".to_owned(),
                    to: "Clean".to_owned(),
                },
            }),
            StepFacts {
                reach: Reach::Definition,
                touched: Touched::Graph(GraphId::Compound(CompoundId::from_u128(9))),
            },
        ),
        (
            "interface edit dropping a constant",
            interface_port_removal(),
            StepFacts {
                reach: Reach::Program,
                touched: Touched::Several,
            },
        ),
    ];
    let kind = |step: &UndoStep| match step {
        UndoStep::Graph { .. } => 0,
        UndoStep::Compound(_) => 1,
        UndoStep::Interface(_) => 2,
        UndoStep::Side(_) => 3,
        UndoStep::Definition(_) => 4,
        UndoStep::CompoundName(_) => 5,
    };
    let covered: BTreeSet<u8> = cases.iter().map(|(_, step, _)| kind(step)).collect();
    assert_eq!(covered.len(), 6, "a case for every kind");
    for (what, step, expected) in &cases {
        assert!(
            !step.is_noop(),
            "{what}: a degenerate step would pin nothing"
        );
        assert_eq!(step.facts(), *expected, "{what}");
    }
}

/// An edit of a graph reaches as far as the furthest thing it changes, and its revert puts the
/// document back exactly, whatever it changed.
#[test]
fn a_graph_edit_reaches_what_it_changes_and_reverts_exactly() {
    let edited = Edited::new();
    let Edited {
        ref fixture,
        a,
        b,
        ghost,
        tie,
    } = edited;
    let free = InputPort::new(a, PortId::new(1));
    let fed = InputPort::new(b, PortId::new(1));
    let constant = || Some(Binding::Const(ConstValue::Int(1)));
    for (what, intent, reach) in [
        (
            "a node's removal",
            GraphIntent::RemoveNode { node_id: a },
            Reach::Program,
        ),
        (
            "a ghost node's removal",
            GraphIntent::RemoveNode { node_id: ghost },
            Reach::Program,
        ),
        ("a move", drag(a, Vec2::splat(5.0)), Reach::Layout),
        (
            "a move of a tie",
            drag(tie, Vec2::splat(5.0)),
            Reach::Layout,
        ),
        (
            "a rename",
            GraphIntent::RenameNode {
                node_id: a,
                to: "longer".to_owned(),
            },
            Reach::Definition,
        ),
        (
            "a constant on a free input",
            GraphIntent::set_input(free, constant()),
            Reach::Program,
        ),
        (
            "a constant in place of a tied wire",
            GraphIntent::set_input(fed, constant()),
            Reach::Program,
        ),
        (
            "a selection",
            GraphIntent::SetSelection {
                to: [ItemId::Node(a)].into(),
            },
            Reach::Navigation,
        ),
        (
            "a raise",
            GraphIntent::Raise { node_id: a },
            Reach::Navigation,
        ),
        (
            "a cache mode",
            GraphIntent::SetNodeProperty {
                node_id: a,
                to: NodeProperty::RuntimeCache(CacheMode::ALWAYS),
            },
            Reach::Program,
        ),
        (
            "a disabled flag",
            GraphIntent::SetNodeProperty {
                node_id: a,
                to: NodeProperty::Disabled(true),
            },
            Reach::Program,
        ),
        (
            "a subscription",
            GraphIntent::SetSubscription {
                subscription: Subscription::new(EventPort::new(a, PortId::new(1)), b),
                to: true,
            },
            Reach::Program,
        ),
        (
            "a tie's removal",
            GraphIntent::RemoveTie { tie },
            Reach::Layout,
        ),
    ] {
        let mut document = fixture.document.clone();
        let step = intent
            .commit_one(&mut document, &fixture.library)
            .unwrap()
            .unwrap_or_else(|| panic!("{what}: no step"));
        let facts = StepFacts {
            reach,
            touched: Touched::Graph(GraphId::Main),
        };
        assert_eq!(step.facts(), facts, "{what}");
        document
            .validate()
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        let after = document.clone();
        assert_ne!(after, fixture.document, "{what}");
        step.revert(&mut document);
        assert_eq!(document, fixture.document, "{what}: reverted");
        step.apply(&mut document);
        assert_eq!(document, after, "{what}: applied again");
    }
}

/// Later edits of a held gesture fold into its open step, whatever they change: a revert of the one
/// step gives back what was there before the first, and an apply what the last left. An edit of
/// another graph does not fold.
#[test]
fn a_held_gesture_folds_its_edits_into_one_step() {
    let mut edited = Edited::new();
    let Edited { a, b, tie, .. } = edited;
    let before = edited.fixture.document.clone();
    let mut open = edited.step(GraphIntent::MoveSelection {
        members: [a, b]
            .map(|node_id| DragStart {
                item: ItemId::Node(node_id),
                pos: Vec2::ZERO,
            })
            .into(),
        offset: Vec2::new(10.0, 0.0),
    });
    // `b` stays at (10, 0) from here on, and each later edit brings in a thing of its own.
    for intent in [
        drag(a, Vec2::new(25.0, 0.0)),
        GraphIntent::Raise { node_id: a },
        drag(tie, Vec2::new(7.0, 7.0)),
        GraphIntent::RemoveNode { node_id: b },
    ] {
        let step = edited.step(intent);
        open.absorb(step).expect("one graph's edits fold");
    }
    let after = edited.fixture.document.clone();
    assert_eq!(
        after.main_view.node_placements[&a].pos,
        Vec2::new(25.0, 0.0)
    );
    let mut document = after.clone();
    open.revert(&mut document);
    assert_eq!(document, before);
    open.apply(&mut document);
    assert_eq!(document, after);

    let UndoStep::Graph { patch, .. } = open else {
        panic!("a fold keeps the kind");
    };
    let mut elsewhere = UndoStep::Graph {
        graph: GraphId::Compound(CompoundId::from_u128(1)),
        patch,
    };
    let here = edited.step(drag(a, Vec2::ZERO));
    elsewhere
        .absorb(here)
        .expect_err("an edit of another graph is no frame of this one");
}

/// A gesture that ends where it started changes nothing, though each of its frames did.
#[test]
fn a_gesture_back_at_its_start_is_a_noop() {
    let mut edited = Edited::new();
    let a = edited.a;
    let mut open = edited.step(drag(a, Vec2::splat(5.0)));
    assert!(!open.is_noop());
    let back = edited.step(drag(a, Vec2::ZERO));
    open.absorb(back).expect("one graph's edits fold");
    assert!(open.is_noop());
    assert_eq!(open.facts().reach, Reach::Navigation);
}

/// A replay over a document that something else wrote would lose what it holds, so it is refused.
#[test]
#[should_panic(expected = "does not hold what the history left there")]
fn a_replay_refuses_a_slot_written_past_the_history() {
    let mut edited = Edited::new();
    let a = edited.a;
    let moved = edited.step(drag(a, Vec2::splat(5.0)));
    let view = &mut edited.fixture.document.main_view;
    view.node_placements.get_mut(&a).unwrap().pos = Vec2::splat(6.0);
    moved.revert(&mut edited.fixture.document);
}
