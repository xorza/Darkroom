use glam::Vec2;
use palantir::PointerButton;
use scenarium::{Binding, GraphId, InputPort, OutputPort, PortId};

use crate::core::document::internals::DocumentFixture;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::port_ref::PortRef;

fn center(h: &CanvasHarness, port: PortRef) -> Option<Vec2> {
    h.graph_ui
        .geometry()
        .ports
        .center(&h.document().main_view, port)
}

/// A node scrolled off-screen keeps resolvable port centers, and loses them once the document stops
/// holding it. A culled node records nothing, so its glyphs' centers come of the persistent offsets, keeping a wire anchored to the off-screen end it runs to. Absence from
/// the scene can't be grounds for eviction (a closed tab looks the same), so eviction follows
/// whether the document still holds the node.
#[test]
fn a_culled_nodes_ports_stay_anchored_until_its_node_leaves_the_document() {
    let mut fixture = DocumentFixture::probes(2);
    let (stays, leaves) = (fixture.node(0), fixture.node(1));
    fixture.document.graphs.main_mut().set_input_binding(
        InputPort::new(leaves, PortId::new(1)),
        Binding::wire(stays, PortId::new(1)),
    );

    // Both on screen and recorded, so every glyph has a fresh offset cached.
    let mut h = CanvasHarness::new(fixture);
    h.prime(2);

    let out_port = PortRef::output(leaves, PortId::new(1));
    let anchored = center(&h, out_port).expect("a recorded port resolves its center");

    // Scroll it far past the viewport. Two frames: the first still reads the on-screen record, the
    // second is the culled one.
    let before = h.document().main_view.node_placements[&leaves].pos;
    let shift = Vec2::new(6000.0, 4000.0);
    h.document_mut()
        .main_view
        .node_placements
        .get_mut(&leaves)
        .unwrap()
        .pos = before + shift;
    h.prime(2);

    let culled = center(&h, out_port).expect("a culled port still resolves, off the cached offset");
    // It tracks the move rather than sticking where it last painted: the center travelled as far
    // as the node did. Within 0.01: both centers are a position plus the cached offset in f32,
    // and near 6000 one rounding is about 0.0005, while a stale center would miss by thousands.
    assert!(
        (culled - anchored - shift).length() < 0.01,
        "expected the center to move by {shift:?}, got {:?}",
        culled - anchored,
    );

    // The node the document keeps holds its cached size; the other is still cached, as off-screen
    // is not deleted.
    for id in [stays, leaves] {
        assert!(
            h.node_world_rect(id).is_some(),
            "an off-screen node is not a deleted one",
        );
    }

    // Now the document drops it for real, and the sweep runs against that document, as in
    // production. Read off `measured` directly: `node_world_rect` resolves through a
    // `NodeCtx`, which a deleted node no longer has.
    h.document_mut().remove_node(GraphId::Main, leaves);
    h.graph_ui.retain_nodes(h.ctx.open.document().graphs.main());
    assert!(
        !h.graph_ui.geometry().measured.contains_key(&leaves),
        "a node the document stopped holding releases its cached size",
    );
    assert!(
        h.graph_ui.geometry().measured.contains_key(&stays),
        "and its neighbour keeps its own",
    );
    assert!(
        h.node_world_rect(stays).is_some(),
        "which still resolves through the live node",
    );
    // The port offsets went with it, so the next culled rebuild has nothing
    // left to reconstruct from.
    h.prime(1);
    assert_eq!(
        center(&h, out_port),
        None,
        "an evicted node's ports stop resolving",
    );
}

/// A node replaced while it is off screen is measured again where it stands: the wire that moved
/// from its input 1 to input 5 of the new func ends on that port, at the very offset it has once
/// scrolled in. An edit that leaves its shape keeps what was measured.
#[test]
fn a_node_replaced_off_screen_is_measured_again() {
    use scenarium::{DataType, FuncId, InputDecl, Node, OutputDecl, internals};

    use crate::core::edit::document_queue::DocumentQueue;
    use crate::core::edit::graph_intent::GraphIntent;

    let func = |inputs: &[(u32, &str)]| {
        let mut func = internals::stub_func(FuncId::unique(), "node").pure();
        for &(id, name) in inputs {
            func = func.input(id, InputDecl::optional(name, DataType::Int));
        }
        func.output(1, OutputDecl::new("out", DataType::Int))
            .build()
    };
    let old = func(&[(1, "in")]);
    let new = func(&[(4, "a much longer name"), (5, "in")]);
    let mut fixture = DocumentFixture::default();
    let [from, to] = [0; 2].map(|_| fixture.add(&old));
    fixture.library.add(new.clone());
    fixture.wire(
        OutputPort::new(from, PortId::new(1)),
        InputPort::new(to, PortId::new(1)),
    );
    let mut h = CanvasHarness::new(fixture);
    let near = h.document().main_view.node_placements[&to].pos;
    let place = |h: &mut CanvasHarness, pos: Vec2| {
        let placements = &mut h.document_mut().main_view.node_placements;
        placements.get_mut(&to).unwrap().pos = pos;
        h.prime(2);
    };
    h.prime(2);
    let shift = Vec2::new(6000.0, 0.0);
    place(&mut h, near + shift);
    let size = |h: &CanvasHarness| h.graph_ui.geometry().measured[&to].size;
    let before = size(&h);

    // Of the other node alone, so this one's shape holds, and it stays culled.
    let mut queue = DocumentQueue::default();
    queue.push_graph(
        GraphId::Main,
        GraphIntent::RenameNode {
            node_id: from,
            to: "renamed".to_owned(),
        },
    );
    let _ = h.ctx.open.drain_requests(&mut queue, &h.ctx.library);
    h.prime(1);
    assert!(!h.graph_ui.geometry().has_unmeasured());
    assert_eq!(size(&h), before);

    h.ctx.replace(GraphId::Main, to, Node::from(&new));
    let port = InputPort::new(to, PortId::new(5));
    let bound = h.document().graphs.main().wiring().binding(port).cloned();
    assert_eq!(bound, Some(Binding::wire(from, PortId::new(1))));
    h.prime(2);
    let port = PortRef::from(port);
    let culled = center(&h, port).expect("the new port is measured off screen");
    assert_ne!(size(&h), before);
    assert!(!h.graph_ui.geometry().has_unmeasured());

    place(&mut h, near);
    let shown = center(&h, port).unwrap();
    // Within f32 rounding near 6000.
    assert!((culled - shift - shown).length() < 1e-3, "{culled} {shown}");
}

/// A drag frame moves its node in the drain between the input stage and the record, and the ports
/// the record draws wires to sit on the moved node: each center keeps its offset from the node's
/// position in the document the record reads, not the position before the move.
#[test]
fn a_dragged_nodes_ports_follow_it_in_the_frame_that_moves_it() {
    let mut h = CanvasHarness::new(DocumentFixture::probes(2));
    let node = h.node(0);
    let port = PortRef::output(node, PortId::new(1));
    h.prime(2);
    let pos = |h: &CanvasHarness| h.document().main_view.node_placements[&node].pos;
    let offset = |h: &CanvasHarness| center(h, port).unwrap() - pos(h);
    let rest = offset(&h);

    let grab = h.node_center(node);
    h.ui.press(grab, PointerButton::Left);
    h.frame_applied();
    let mut moves = 0;
    for step in 1..=3 {
        h.ui.drag_to(grab + Vec2::new(37.0, -21.0) * step as f32);
        for _ in 0..2 {
            let before = pos(&h);
            h.frame_applied();
            moves += usize::from(pos(&h) != before);
            // Within f32 rounding: each frame measures the offset again off rects laid out at
            // the moved position, whose sums round a few ulps apart; a frame behind is the
            // whole step of about 43 px.
            let drift = (offset(&h) - rest).abs().max_element();
            assert!(
                drift < 1e-3,
                "step {step}: {:?} against {rest:?}",
                offset(&h)
            );
        }
    }
    assert_eq!(moves, 3, "each step moved the node in one frame");
}

/// A ghost wire ends on its ghost dot, though the port it named was measured while the node declared
/// it: that offset outlives the declaration.
#[test]
fn a_ghost_wire_ends_on_the_dot_and_not_where_its_port_was() {
    use scenarium::{DataType, FuncId, GhostBinding, InputDecl, InputState, OutputDecl, internals};

    use crate::core::document::wire_key::{DataWire, WireKey};
    use crate::gui::pane::graph_ui::scene::tie_layout::WireSpan;
    use crate::gui::pane::graph_ui::scene::wire::WireForm;
    use crate::gui::pane::graph_ui::wid;

    let id = FuncId::unique();
    let declares = |input: u32| {
        internals::stub_func(id, "changes")
            .pure()
            .input(input, InputDecl::optional("in", DataType::Int))
            .output(1, OutputDecl::new("out", DataType::Int))
            .build()
    };
    let mut fixture = DocumentFixture::default();
    let [from, to] = [0, 1].map(|_| fixture.add(&declares(1)));
    let wire = DataWire {
        output: OutputPort::new(from, PortId::new(1)),
        input: InputPort::new(to, PortId::new(1)),
    };
    let key = fixture.wire(wire.output, wire.input);
    assert_eq!(key, WireKey::Data(wire));
    let mut h = CanvasHarness::new(fixture);
    h.prime(2);
    let form = |h: &CanvasHarness| WireForm::of(h.ctx.graph_ctx(), key);
    let span =
        |h: &CanvasHarness| WireSpan::of(h.graph_ui.geometry(), h.ctx.graph_ctx(), key, form(h));
    let port = PortRef::from(wire.input);
    assert_eq!(form(&h), WireForm::Live);
    assert_eq!(span(&h).map(|span| span.end), center(&h, port));

    h.ctx.library.remove(id);
    h.ctx.library.add(declares(2));
    let ghost = GhostBinding::from(Binding::Wire(wire.output));
    h.document_mut()
        .graphs
        .main_mut()
        .set_input_state(wire.input, InputState::Ghost(ghost));
    h.prime(2);
    assert_eq!(form(&h), WireForm::Ghost);
    let end = span(&h).expect("the ghost dot measured").end;
    let dot = h.ui.rect(wid::ghost_port(GraphId::Main, port)).unwrap();
    // Within f32 rounding of a screen point.
    assert!(h.screen(end).distance(dot.center()) < 1e-3);
    let was = center(&h, port).expect("the offset is kept");
    assert!(was.distance(end) > 10.0, "{was} against {end}");
}
