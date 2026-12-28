use super::*;
use glam::Vec2;
use scenarium::GraphId;

use crate::core::document::internals::DocumentFixture;
use crate::core::edit::document_request::DocumentRequest;
use crate::gui::pane::graph_ui::gesture::gestures::HeldGesture;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::pane::graph_ui::wid;

/// The breaker cuts a node where the document says it is, not where it last painted. The two
/// rects are one frame apart when something (an undo, say) moves a node under a live gesture, as
/// `NodeCtx::pos` is mirrored pre-record while the body's arranged rect is still last frame's.
/// The cut lands only if the probe reads the same `node_world_rect` the cull and the rubber band
/// do.
#[test]
fn the_breaker_cuts_a_node_at_its_current_position_not_its_last_painted_one() {
    use palantir::PointerButton;

    const SCRIBBLE_FROM: Vec2 = Vec2::new(600.0, 600.0);
    const SCRIBBLE_TO: Vec2 = Vec2::new(600.0, 420.0);

    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    let node = h.node(0);
    h.prime(2);

    let body = h.node_rect(node);
    assert!(
        !body.contains(SCRIBBLE_TO),
        "the scribble must start out clear of the node, else the move proves nothing"
    );

    h.ui.press(SCRIBBLE_FROM, PointerButton::Right);
    h.ui.drag_to(SCRIBBLE_TO);
    let scribbling = h.frame();
    assert!(
        scribbling.is_empty(),
        "a scribble in flight severs nothing until release: {scribbling:?}"
    );

    // Move the node onto the scribble's far end: the document says it is here while its arranged
    // rect still says it is back there.
    h.document_mut()
        .main_view
        .node_placements
        .get_mut(&node)
        .unwrap()
        .pos = SCRIBBLE_TO - Vec2::new(body.size.w, body.size.h) * 0.5;
    h.frame();

    h.ui.release(PointerButton::Right);
    let released = h.frame();
    assert!(
        matches!(released[..], [GraphIntent::RemoveNode { node_id }] if node_id == node),
        "the release cuts the node the scribble now crosses: {released:?}"
    );
}

/// A node the scribble crossed stays cut when the canvas pans it out of view before the release:
/// a culled node is unpainted, not unprobed.
#[test]
fn the_breaker_cuts_a_node_it_crossed_after_a_pan_moves_it_out_of_view() {
    use palantir::PointerButton;

    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    let node = h.node(0);
    h.prime(2);
    let body = h.node_rect(node);

    // A stroke across the node's middle: it latches where the drag starts, and each later frame
    // extends it to the pointer.
    let y = body.center().y;
    let start = Vec2::new(body.min.x - 40.0, y);
    h.ui.press(start, PointerButton::Right);
    h.ui.drag_to(start + Vec2::new(10.0, 0.0));
    assert!(h.frame().is_empty(), "nothing is cut before the release");
    h.ui.drag_to(Vec2::new(body.min.x + body.size.w + 40.0, y));
    assert!(h.frame().is_empty(), "nothing is cut before the release");

    h.document_mut().main_view.viewport.pan += Vec2::new(-5000.0, 0.0);
    h.frame();
    assert!(
        h.ui.rect(wid::body(GraphId::Main, node)).is_none(),
        "the node is culled now"
    );

    h.ui.release(PointerButton::Right);
    let released = h.frame();
    assert!(
        matches!(released[..], [GraphIntent::RemoveNode { node_id }] if node_id == node),
        "the release cuts the node it crossed: {released:?}"
    );
}

/// A flick is one move in one frame: the stroke runs from the press, not from where the drag
/// latched, so it cuts the wire it passed.
#[test]
fn a_flick_across_a_wire_cuts_it() {
    use palantir::{InputEvent, PointerButton};
    use scenarium::{InputPort, OutputPort, PortId};

    let mut fixture = DocumentFixture::default();
    let from = fixture.node_at(Vec2::new(40.0, 200.0));
    let to = fixture.node_at(Vec2::new(700.0, 200.0));
    let (output, input) = (
        OutputPort::new(from, PortId::new(1)),
        InputPort::new(to, PortId::new(1)),
    );
    fixture.wire(output, input);
    let mut h = CanvasHarness::new(fixture);
    h.prime(2);
    let middle = (h.port_center(output.into()) + h.port_center(input.into())) * 0.5;
    let scribble = |h: &mut CanvasHarness| {
        h.ui.press(middle - Vec2::new(0.0, 40.0), PointerButton::Right);
        h.ui.drag_to(middle + Vec2::new(0.0, 40.0));
        h.frame();
        assert!(matches!(
            h.graph_ui.gestures.held(),
            Some(HeldGesture::Cut(_))
        ));
    };
    // Another application took the focus: nobody finished the line, so it cuts nothing.
    scribble(&mut h);
    h.ui.on_input(InputEvent::SurfaceFocusLost);
    let cut_off = h.frame();
    assert!(cut_off.is_empty(), "{cut_off:?}");
    assert!(!matches!(
        h.graph_ui.gestures.held(),
        Some(HeldGesture::Cut(_))
    ));

    scribble(&mut h);
    h.ui.release(PointerButton::Right);
    let released = h.frame();
    assert!(
        matches!(released[..], [GraphIntent::SetInput { input: cut, to: None }] if cut == input),
        "{released:?}"
    );
}

/// A wire the scribble crossed stays cut when the canvas pans it out of view before the release.
#[test]
fn the_breaker_cuts_a_wire_it_crossed_after_a_pan_moves_it_out_of_view() {
    use palantir::PointerButton;
    use scenarium::{Binding, InputPort, PortId};

    use crate::gui::port_ref::PortRef;

    let mut fixture = DocumentFixture::probes(2);
    let (producer, consumer) = (fixture.node(0), fixture.node(1));
    let input = InputPort::new(consumer, PortId::new(1));
    fixture
        .document
        .graphs
        .main_mut()
        .set_input_binding(input, Binding::wire(producer, PortId::new(1)));
    fixture
        .document
        .main_view
        .node_placements
        .get_mut(&consumer)
        .unwrap()
        .pos
        .x += 400.0;
    let mut h = CanvasHarness::new(fixture);
    h.prime(2);

    // Down past the wire's middle, where a cubic with mirrored handles passes.
    let middle = (h.port_center(PortRef::output(producer, PortId::new(1)))
        + h.port_center(PortRef::input(consumer, PortId::new(1))))
        * 0.5;
    let start = middle - Vec2::new(0.0, 40.0);
    h.ui.press(start, PointerButton::Right);
    h.frame();
    h.ui.drag_to(start + Vec2::new(0.0, 6.0));
    h.frame();
    h.ui.drag_to(middle + Vec2::new(0.0, 40.0));
    h.frame();
    h.frame();

    h.document_mut().main_view.viewport.pan += Vec2::new(0.0, -5000.0);
    h.frame();
    h.ui.release(PointerButton::Right);
    let released = h.frame();
    assert!(
        matches!(released[..], [GraphIntent::SetInput { input: cut, to: None }] if cut == input),
        "the release cuts the wire it crossed: {released:?}"
    );
}

/// A release that cuts a node drops the cuts of its own inputs: the removal takes its wires, so a
/// separate unbind would only add history. A stroke across the wire into the consumer's body cuts
/// the consumer alone.
#[test]
fn a_cut_node_takes_the_cuts_of_its_own_inputs() {
    use palantir::PointerButton;
    use scenarium::{Binding, InputPort, PortId};

    use crate::gui::port_ref::PortRef;

    let mut fixture = DocumentFixture::probes(2);
    let (producer, consumer) = (fixture.node(0), fixture.node(1));
    fixture.document.graphs.main_mut().set_input_binding(
        InputPort::new(consumer, PortId::new(1)),
        Binding::wire(producer, PortId::new(1)),
    );
    fixture
        .document
        .main_view
        .node_placements
        .get_mut(&consumer)
        .unwrap()
        .pos
        .x += 400.0;
    let mut h = CanvasHarness::new(fixture);
    h.prime(2);

    let middle = (h.port_center(PortRef::output(producer, PortId::new(1)))
        + h.port_center(PortRef::input(consumer, PortId::new(1))))
        * 0.5;
    let start = middle - Vec2::new(0.0, 40.0);
    h.ui.press(start, PointerButton::Right);
    h.frame();
    for to in [
        start + Vec2::new(0.0, 6.0),
        middle + Vec2::new(0.0, 40.0),
        h.node_center(consumer),
    ] {
        h.ui.drag_to(to);
        h.frame();
    }
    h.frame();
    h.ui.release(PointerButton::Right);
    let released = h.frame();
    assert!(
        matches!(released[..], [GraphIntent::RemoveNode { node_id }] if node_id == consumer),
        "the node alone, its input's cut dropped: {released:?}"
    );
}

/// A release cuts a crossed wire while the graph holds it, live or as a ghost, and leaves the
/// constant an undo put back in its place.
#[test]
fn a_release_cuts_only_a_wire_the_graph_still_holds() {
    use scenarium::{Binding, ConstValue, GhostBinding, InputPort, InputState, OutputPort, PortId};

    use crate::gui::graph_ctx::test_internals::GraphCtxFixture;

    let cuts = |state: fn(OutputPort) -> InputState| {
        let mut fixture = DocumentFixture::default();
        let from = fixture.node_at(Vec2::new(40.0, 200.0));
        let to = fixture.node_at(Vec2::new(700.0, 200.0));
        let output = OutputPort::new(from, PortId::new(1));
        let input = InputPort::new(to, PortId::new(1));
        let wire = fixture.wire(output, input);
        let graph = fixture.document.graphs.main_mut();
        graph.set_input_state(input, state(output));
        let ctx = GraphCtxFixture::over(fixture);
        let cut = CutMarks {
            wires: vec![wire],
            nodes: Vec::new(),
        };
        let mut out = Requests::default();
        release(&cut, ctx.graph_ctx(), &mut out);
        let cuts: Vec<_> = out
            .document()
            .drain()
            .map(|request| {
                matches!(
                    request,
                    DocumentRequest::Graph {
                        intent: GraphIntent::SetInput { input: cut, to: None },
                        ..
                    } if cut == input
                )
            })
            .collect();
        cuts
    };
    let nothing: [bool; 0] = [];
    assert_eq!(
        cuts(|_| InputState::Live(Binding::Const(ConstValue::Int(5)))),
        nothing
    );
    assert_eq!(
        cuts(|output| InputState::Live(Binding::Wire(output))),
        [true]
    );
    assert_eq!(
        cuts(|output| InputState::Ghost(GhostBinding::from(Binding::Wire(output)))),
        [true]
    );
}

/// A stroke across an event wire removes the subscription, and one undo puts it back.
#[test]
fn a_stroke_across_an_event_wire_cuts_it() {
    use palantir::PointerButton;
    use scenarium::{
        Compound, CompoundId, EventDecl, EventPort, EventPorts, Interface, PortId, TriggerPort,
    };

    use crate::core::document::internals::insert_compound;

    let mut fixture = DocumentFixture::default();
    let emitter = fixture.node_at(Vec2::new(40.0, 40.0));
    let id = CompoundId::from_u128(1);
    let interface = Interface::default()
        .with_event_ports(EventPorts {
            events: vec![],
            trigger: Some(EventDecl::new("go")),
        })
        .unwrap();
    insert_compound(&mut fixture.document, id, Compound::new("relay", interface));
    let instance = fixture.add_instance(id);
    let fixture = fixture.placed(instance, Vec2::new(700.0, 40.0));
    let event = EventPort::new(emitter, PortId::new(1));
    let mut fixture = fixture;
    fixture.subscribe(event, instance);
    let mut h = CanvasHarness::new(fixture);
    h.prime(3);
    let subscriptions =
        |h: &CanvasHarness| h.document().graphs.main().wiring().subscriptions().count();
    assert_eq!(subscriptions(&h), 1);
    let [start, end] = [
        wid::event_glyph(GraphId::Main, event),
        wid::trigger_glyph(GraphId::Main, TriggerPort::from(instance)),
    ]
    .map(|glyph| h.ui.rect(glyph).expect("the glyph shows").center());
    let middle = (start + end) * 0.5;
    h.ui.press(middle - Vec2::new(0.0, 40.0), PointerButton::Right);
    h.ui.drag_to(middle + Vec2::new(0.0, 40.0));
    h.frame_applied();
    h.ui.release(PointerButton::Right);
    h.frame_applied();
    assert_eq!(subscriptions(&h), 0);
    let _facts = h.ctx.open.undo();
    assert_eq!(subscriptions(&h), 1);
}
