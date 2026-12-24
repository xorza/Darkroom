use std::collections::BTreeSet;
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
use crate::core::document::graph_view::GraphView;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::item_id::ItemId;
use crate::core::document::tie::TieId;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::open_document::OpenDocument;

/// A document holding compound `id`, one node inside it, and one instance of it in the main
/// graph; returns the instance's id.
fn holder(fixture: &mut DocumentFixture, id: CompoundId) -> NodeId {
    let mut compound = Compound::new("Denoise", Interface::default());
    compound.graph.add(fixture.plain_node());
    insert_compound(&mut fixture.document, id, compound);
    fixture.add_instance(id)
}

fn paste(open: &mut OpenDocument, library: &Library, text: &str) {
    let clip = Clip::parse(text).expect("the text is a clip");
    let mut queue = DocumentQueue::default();
    let plan = clip
        .paste(
            open.document(),
            GraphId::Main,
            library,
            Vec2::new(40.0, 40.0),
        )
        .expect("the clip fits the document");
    queue.push_plan(GraphId::Main, plan);
    let _ = open.drain_requests(&mut queue, library);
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
/// definition, a paste brings the copied one under a fresh id. A field no clip type holds makes
/// the text no clip.
#[test]
fn a_paste_brings_its_compounds_by_digest() {
    let id = CompoundId::from_u128(1);
    let mut source = DocumentFixture::default();
    let instance = holder(&mut source, id);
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
    paste(&mut open, &library, &text);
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

    paste(&mut open, &library, &text);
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
    queue.push_graph(
        GraphId::Compound(id),
        GraphIntent::RenameNode {
            node_id: inside,
            to: "changed here".to_string(),
        },
    );
    let _ = open.drain_requests(&mut queue, &library);
    paste(&mut open, &library, &text);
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
/// that holds what the clip's manifest says it declared.
#[test]
fn a_clip_naming_a_func_this_library_lacks() {
    use scenarium::{DetachReason, Unresolved};

    use crate::core::clip::error::PasteError;
    use crate::core::edit::error::MalformedIntent;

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

    let refused = copy(node)
        .paste(&Document::default(), GraphId::Main, &lacking, Vec2::ZERO)
        .unwrap_err();
    assert!(
        matches!(
            refused,
            PasteError::Malformed(MalformedIntent::UnresolvedNode { .. })
        ),
        "{refused:?}"
    );

    let mut open = OpenDocument::over(Document::default());
    paste(&mut open, &lacking, &copy(instance).to_text());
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
/// tie the clip lacks, and a path that is relative, on a node, kept as a ghost, inside a compound or
/// as an interface input's default.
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
    twice.compounds.extend(clip().compounds);
    assert!(Clip::parse(&twice.to_text()).is_none());
    let mut nil = clip();
    nil.compounds[0].id = CompoundId::from_u128(0);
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
    paste(&mut open, &library, &text);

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

/// A clip that lists a compound before the one it places pastes as the one a copy makes.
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
    let mut reversed = clip_of(&source, instance);
    let order = |clip: &Clip| {
        clip.compounds
            .iter()
            .map(|held| held.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&reversed), [inner, outer]);
    reversed.compounds.reverse();
    let mut open = OpenDocument::over(Document::default());
    paste(&mut open, &source.library, &reversed.to_text());
    let graphs = &open.document().graphs;
    for id in [outer, inner] {
        assert_eq!(graphs.compound(id), source.document.graphs.compound(id));
    }
    assert_eq!(placed(open.document()), [outer]);
}
