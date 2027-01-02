use glam::Vec2;
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DataType, FuncId, GraphId, InputDecl, InputPort,
    Interface, Library, Node, Numbered, OutputDecl, OutputPort, PortId, Ports, internals,
};

use crate::core::document::Document;
use crate::core::document::compound_side::{CompoundSide, ReadOnly};
use crate::core::document::internals::{DocumentFixture, add_instance, insert_compound};
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::compound_intent::{CompoundIntent, NewCompound};
use crate::core::edit::error::{EditRefusal, IntentError};
use crate::core::edit::landing::{Landing, Losses};
use crate::core::edit::plan::Plan;
use crate::core::edit::step::undo_step::UndoStep;

fn commit(
    document: &mut Document,
    library: &Library,
    intent: CompoundIntent,
) -> Result<Vec<UndoStep>, IntentError> {
    let mut landing = Landing::default();
    intent.commit(document, library, &mut landing)?;
    Ok(landing.steps)
}

fn input(id: u32, name: &str) -> Numbered<InputDecl> {
    Numbered::new(PortId::new(id), InputDecl::optional(name, DataType::Int))
}

fn inputs(decls: Vec<Numbered<InputDecl>>) -> Interface {
    Interface::new(Ports {
        inputs: decls,
        outputs: vec![],
    })
}

/// A definition comes in and goes out with its side, and an undo of each restores the document;
/// a removal while a node places the compound is refused, naming how many do.
#[test]
fn a_definition_comes_and_goes_with_its_side_unless_placed() {
    let DocumentFixture {
        mut document,
        library,
    } = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    let compound = Compound::new("inner", Interface::default());
    let side = CompoundSide::new(&compound.graph);
    let empty = document.clone();
    let added = commit(
        &mut document,
        &library,
        CompoundIntent::Add(Box::new(NewCompound {
            id,
            compound: compound.clone(),
            side: side.clone(),
            library: None,
            ghosted: 0,
        })),
    )
    .unwrap();
    assert_eq!(document.graphs.compound(id), Some(compound.as_ref()));
    assert_eq!(document.sides[&id], side);
    document.validate().unwrap();
    let with = document.clone();

    let placed = add_instance(&mut document, id);
    assert_eq!(
        commit(&mut document, &library, CompoundIntent::Remove { id }).unwrap_err(),
        IntentError::Refused(EditRefusal::CompoundInUse { uses: 1 })
    );
    document.graphs.main_mut().detach_node(placed);
    document.main_view.node_placements.remove(&placed);
    assert_eq!(document, with);

    let removed = commit(&mut document, &library, CompoundIntent::Remove { id }).unwrap();
    assert_eq!(document, empty);
    UndoStep::revert_all(&removed, &mut document);
    assert_eq!(
        document, with,
        "an undone removal brings the side back as it was"
    );
    UndoStep::revert_all(&added, &mut document);
    assert_eq!(document, empty);
}

/// What a definition lost on entering counts with its step: a plan refused after it gives both
/// back, and leaves what landed before the plan.
#[test]
fn a_refused_plan_gives_back_what_it_lost() {
    let DocumentFixture {
        mut document,
        library,
    } = DocumentFixture::default();
    let [placed, entering, refused] = [1, 2, 3].map(CompoundId::from_u128);
    insert_compound(
        &mut document,
        placed,
        Compound::new("placed", Interface::default()),
    );
    add_instance(&mut document, placed);
    let add = |id, ghosted| {
        let compound = Compound::new("inner", Interface::default());
        CompoundIntent::Add(Box::new(NewCompound {
            id,
            side: CompoundSide::new(&compound.graph),
            compound,
            library: None,
            ghosted,
        }))
    };
    let mut landing = Landing::default();
    let lost = |entered_ghosts| Losses {
        entered_ghosts,
        ..Losses::default()
    };
    add(entering, 2)
        .commit(&mut document, &library, &mut landing)
        .unwrap();
    assert_eq!((landing.steps.len(), landing.losses), (1, lost(2)));

    let before = document.clone();
    let mut plan = Plan::default();
    plan.compound(add(refused, 3));
    plan.compound(CompoundIntent::Remove { id: placed });
    assert_eq!(
        plan.commit(&mut document, &library, &mut landing),
        Err(EditRefusal::CompoundInUse { uses: 1 }.into())
    );
    assert_eq!((landing.steps.len(), landing.losses), (1, lost(2)));
    assert_eq!(document, before);
}

/// A reorder of the interface drops nothing and changes no view. A removed port takes the wire on
/// the instance and the wire from the boundary node inside, each with its route and the tie only
/// it held, and an undo brings both back.
#[test]
fn an_interface_edit_drops_wires_and_their_ties_in_every_graph_and_undo_restores_them() {
    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    let a = PortId::new(1);
    let mut compound = Compound::new("inner", inputs(vec![input(1, "a"), input(2, "b")]));
    let inside = compound.graph.add(fixture.plain_node());
    let inputs_node = compound.graph.inputs_node();
    let inner_input = InputPort::new(inside, PortId::new(1));
    let inner_wire = WireKey::Data(DataWire {
        output: OutputPort::new(inputs_node, a),
        input: inner_input,
    });
    compound
        .graph
        .set_input_binding(inner_input, Binding::Wire(OutputPort::new(inputs_node, a)));
    insert_compound(&mut fixture.document, id, compound);
    let instance = fixture.add_instance(id);
    let producer = fixture.node_at(Vec2::new(0.0, 300.0));
    let outer_wire = fixture.wire(
        OutputPort::new(producer, PortId::new(1)),
        InputPort::new(instance, a),
    );
    let outer_tie = fixture.tie(Vec2::new(50.0, 50.0), [outer_wire]);
    let inner_tie = TieId::from_u128(77);
    let view = &mut fixture.document.sides.get_mut(&id).unwrap().view;
    view.ties.insert(
        inner_tie,
        Tie {
            pos: Vec2::ZERO,
            angle: TieAngle::Auto,
        },
    );
    view.routes.insert(inner_wire, Route::new([inner_tie]));
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    document.validate().unwrap();
    let before = document.clone();

    let reordered = commit(
        &mut document,
        &library,
        CompoundIntent::SetInterface {
            id,
            to: Box::new(inputs(vec![input(2, "b"), input(1, "a")])),
        },
    )
    .unwrap();
    assert_eq!(reordered.len(), 1);
    assert_eq!(
        document.main_view, before.main_view,
        "a reorder changes no view"
    );
    assert_eq!(document.sides, before.sides);
    UndoStep::revert_all(&reordered, &mut document);
    assert_eq!(document, before);

    let removed = commit(
        &mut document,
        &library,
        CompoundIntent::SetInterface {
            id,
            to: Box::new(inputs(vec![input(2, "b")])),
        },
    )
    .unwrap();
    let graph = GraphId::Compound(id);
    assert!(
        document
            .graphs
            .main()
            .wiring()
            .binding(InputPort::new(instance, a))
            .is_none()
    );
    assert!(
        document
            .graphs
            .graph(graph)
            .wiring()
            .binding(inner_input)
            .is_none()
    );
    assert!(document.main_view.routes.is_empty());
    assert!(!document.main_view.ties.contains_key(&outer_tie));
    assert!(document.view(graph).routes.is_empty());
    assert!(document.view(graph).ties.is_empty());
    document.validate().unwrap();
    UndoStep::revert_all(&removed, &mut document);
    assert_eq!(document, before, "both wires, routes and ties come back");
}

/// A rename takes the name trimmed, and an undo puts the old one back; a name another compound
/// holds takes the next free number; a blank name, the current name, or a compound gone since
/// writes nothing.
#[test]
fn a_rename_takes_a_free_name_and_undoes() {
    let DocumentFixture {
        mut document,
        library,
    } = DocumentFixture::default();
    let [denoise, clean] = [1, 2].map(CompoundId::from_u128);
    insert_compound(
        &mut document,
        denoise,
        Compound::new("Denoise", Interface::default()),
    );
    insert_compound(
        &mut document,
        clean,
        Compound::new("Clean", Interface::default()),
    );
    let name = |document: &Document, id| document.graphs.compound(id).unwrap().decl.name.clone();
    let rename = |document: &mut Document, id, to: &str| {
        commit(
            document,
            &library,
            CompoundIntent::Rename {
                id,
                to: to.to_owned(),
            },
        )
        .unwrap()
    };

    let steps = rename(&mut document, denoise, "  Stars  ");
    assert_eq!(steps.len(), 1);
    assert_eq!(name(&document, denoise), "Stars");
    UndoStep::revert_all(&steps, &mut document);
    assert_eq!(name(&document, denoise), "Denoise");

    rename(&mut document, denoise, "Clean");
    assert_eq!(
        name(&document, denoise),
        "Clean 2",
        "a taken name takes a number"
    );
    for unchanged in ["", "   ", "Clean 2"] {
        assert!(
            rename(&mut document, denoise, unchanged).is_empty(),
            "{unchanged:?} writes nothing"
        );
    }
    assert_eq!(name(&document, denoise), "Clean 2");
    assert!(rename(&mut document, CompoundId::from_u128(9), "Gone").is_empty());
}

/// {Denoise, Denoise 2}: the second renamed to "Denoise" keeps its own free number, as the name it
/// holds is not in its way, and a copy of it takes the next one and not a number on its number.
#[test]
fn a_free_name_leaves_the_renamed_one_out_and_counts_on() {
    let DocumentFixture {
        mut document,
        library,
    } = DocumentFixture::default();
    let [first, second] = [1, 2].map(CompoundId::from_u128);
    for (id, name) in [(first, "Denoise"), (second, "Denoise 2")] {
        insert_compound(&mut document, id, Compound::new(name, Interface::default()));
    }
    let rename = CompoundIntent::Rename {
        id: second,
        to: "Denoise".to_owned(),
    };
    assert!(commit(&mut document, &library, rename).unwrap().is_empty());
    assert_eq!(document.free_compound_name("Denoise 2", None), "Denoise 3");
    assert_eq!(document.free_compound_name("Clean", None), "Clean");
}

/// An output that goes leaves each input it fed on its declared default, in the main graph and in
/// a locked compound alike, a constant the interface refuses leaves its input unbound, and an undo
/// gives the document back.
#[test]
fn an_input_an_interface_edit_unwires_takes_its_default() {
    let consumer = internals::stub_func(FuncId::unique(), "consumer")
        .sink()
        .input(1, InputDecl::optional("knob", DataType::Int).default(7i64))
        .input(2, InputDecl::optional("bare", DataType::Int))
        .build();
    let mut fixture = DocumentFixture::default();
    let [source, holder] = [1, 2].map(CompoundId::from_u128);
    let out = PortId::new(1);
    let interface = Interface::new(Ports {
        inputs: vec![input(1, "a")],
        outputs: vec![Numbered::new(out, OutputDecl::new("out", DataType::Int))],
    });
    insert_compound(
        &mut fixture.document,
        source,
        Compound::new("source", interface),
    );
    let mut held = Compound::new("holder", Interface::default());
    let inner_instance = held.graph.add(Node::instance(source));
    let inner = held.graph.add(Node::from(&consumer));
    held.graph.set_input_binding(
        InputPort::new(inner, out),
        Binding::wire(inner_instance, out),
    );
    insert_compound(&mut fixture.document, holder, held);
    fixture
        .document
        .sides
        .get_mut(&holder)
        .unwrap()
        .marks
        .locked = true;
    let instance = fixture.add_instance(source);
    let outer = fixture.add(&consumer);
    let [knob, bare] = [1, 2].map(|port| InputPort::new(outer, PortId::new(port)));
    for port in [knob, bare] {
        fixture.wire(OutputPort::new(instance, out), port);
    }
    let own_input = InputPort::new(instance, PortId::new(1));
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    document
        .graphs
        .main_mut()
        .set_input_binding(own_input, Binding::Const(ConstValue::Int(3)));
    document.graphs.validate_with(&library).unwrap();
    let before = document.clone();

    let emptied = CompoundIntent::SetInterface {
        id: source,
        to: Box::default(),
    };
    let steps = commit(&mut document, &library, emptied).unwrap();
    let main = document.graphs.main();
    let seven = Some(Binding::Const(ConstValue::Int(7)));
    assert_eq!(main.wiring().binding(knob).cloned(), seven);
    assert_eq!(main.wiring().binding(bare), None, "no default declared");
    assert_eq!(main.wiring().binding(own_input), None);
    let inside = document.graphs.graph(GraphId::Compound(holder)).wiring();
    assert_eq!(inside.binding(InputPort::new(inner, out)).cloned(), seven);
    document.graphs.validate_with(&library).unwrap();
    UndoStep::revert_all(&steps, &mut document);
    assert_eq!(document, before);
}

/// The interface of a compound that takes no edit is refused, whatever keeps it.
#[test]
fn a_read_only_compound_keeps_its_interface() {
    let id = CompoundId::from_u128(1);
    for why in [ReadOnly::Locked, ReadOnly::Follows] {
        let mut fixture = DocumentFixture::default();
        let compound = Compound::new("inner", Interface::default());
        insert_compound(&mut fixture.document, id, compound);
        let side = fixture.document.sides.get_mut(&id).unwrap();
        side.marks.locked = why == ReadOnly::Locked;
        side.marks.follows = why == ReadOnly::Follows;
        let DocumentFixture {
            mut document,
            library,
        } = fixture;
        let before = document.clone();
        let intent = CompoundIntent::SetInterface {
            id,
            to: Box::new(inputs(vec![input(1, "a")])),
        };
        assert_eq!(
            intent.commit(&mut document, &library, &mut Landing::default()),
            Err(IntentError::Refused(EditRefusal::ReadOnly { why }))
        );
        assert_eq!(document, before, "{why:?}");
    }
}
