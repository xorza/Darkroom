use super::*;
use scenarium::internals::test_graph::TestGraph;
use scenarium::{DataType, NodeId, PortId};

use crate::core::document::internals::DocumentFixture;
use crate::gui::graph_ctx::test_internals::GraphCtxFixture;
use crate::gui::pane::graph_ui::HeldGesture;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

/// The snap filter reads the input's type against the output's: an `Any` input takes an `Int`
/// output, and a `String` input does not.
#[test]
fn a_wire_lands_where_the_input_takes_the_outputs_type() {
    let mut g = TestGraph::new();
    let producer = g.add("producer", |n| n.output(DataType::Int));
    let any = g.add("any", |n| n.input(DataType::Any));
    let text = g.add("text", |n| n.input(DataType::String));
    let f = GraphCtxFixture::over(g);
    let output = OutputPort::new(producer, PortId::new(1));
    for (node, admitted) in [(any, true), (text, false)] {
        let input = InputPort::new(node, PortId::new(1));
        assert_eq!(admits(f.graph_ctx(), DataWire { output, input }), admitted);
    }
}

/// Undo runs before the canvas input stage, so the node a wire grew out of can vanish mid-drag.
/// The gesture has to let go: `GraphCtx::data_type` panics for a port the graph does not hold, and
/// the preview asks it of the start every frame. Held over the other node's input, its release
/// binds nothing.
#[test]
fn a_wire_drops_when_its_start_node_leaves_the_scene() {
    use palantir::PointerButton;

    let mut h = CanvasHarness::new(DocumentFixture::probes(2));
    let (producer, consumer) = (h.node(0), h.node(1));
    h.prime(2);
    let source = wid::port_circle(GraphId::Main, PortRef::output(producer, PortId::new(1)));
    let over = h.port_center(PortRef::input(consumer, PortId::new(1)));
    h.ui.press(source, PointerButton::Left);
    h.frame();
    h.ui.drag_to(over);
    h.frame();
    assert!(
        matches!(h.held(), Some(HeldGesture::Wire(_))),
        "the wire is held"
    );

    let document = h.document_mut();
    document.graphs.main_mut().detach_node(producer);
    document.main_view.node_placements.remove(&producer);
    h.frame();
    assert!(
        !matches!(h.held(), Some(HeldGesture::Wire(_))),
        "a wire from a vanished node drops"
    );
    h.ui.release(PointerButton::Left);
    assert!(h.frame().is_empty(), "and its release binds nothing");
}

/// A wire whose start port leaves its node drops as one whose node does, and so does one a switch to
/// another application cut off: held over an input that takes it, neither binds.
#[test]
fn a_wire_that_nobody_released_binds_nothing() {
    use palantir::{InputEvent, PointerButton};
    use scenarium::{Compound, CompoundId, Interface, Numbered, OutputDecl, Ports};

    use crate::core::document::internals::insert_compound;

    let id = CompoundId::from_u128(1);
    let giving = Interface::new(Ports {
        inputs: vec![],
        outputs: vec![Numbered::new(
            PortId::new(1),
            OutputDecl::new("out", DataType::Int),
        )],
    });
    for what in ["its port went", "the window lost the focus"] {
        let mut fixture = DocumentFixture::probes(1);
        let compound = Compound::new("source", giving.clone());
        insert_compound(&mut fixture.document, id, compound);
        let consumer = fixture.node(0);
        let producer = fixture.add_instance(id);
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let source = wid::port_circle(GraphId::Main, PortRef::output(producer, PortId::new(1)));
        let over = h.port_center(PortRef::input(consumer, PortId::new(1)));
        h.ui.press(source, PointerButton::Left);
        h.frame();
        h.ui.drag_to(over);
        h.frame();
        assert!(matches!(h.held(), Some(HeldGesture::Wire(_))), "{what}");
        match what {
            "its port went" => h.redefine(id, Interface::default()),
            _ => {
                h.ui.on_input(InputEvent::SurfaceFocusLost);
            }
        }
        let ended = h.frame();
        assert!(ended.is_empty(), "{what}: {ended:?}");
        assert!(!matches!(h.held(), Some(HeldGesture::Wire(_))), "{what}");
        h.ui.release(PointerButton::Left);
        let released = h.frame();
        assert!(released.is_empty(), "{what}: {released:?}");
    }
}

/// A bare drag off a port onto a compatible one of the other side commits the bind, from either
/// end. Drives the whole `GlyphDrag` lifecycle through real input: the latch off the port layer's
/// drag edge, the per-frame snap target (what lies under the pointer, as palantir hides `hovered`
/// from every widget but the drag-capture owner), and the release edge, the layer's
/// [`Drag::Stopped`](palantir::Drag::Stopped).
#[test]
fn a_port_drag_released_over_a_compatible_port_commits_the_binding() {
    use palantir::PointerButton;

    // Two unwired nodes: a producer and a consumer, nothing to trip the cycle check.
    let mut h = CanvasHarness::new(DocumentFixture::probes(2));
    let (producer, consumer) = (h.node(0), h.node(1));
    h.prime(2);
    let output = OutputPort::new(producer, PortId::new(1));
    let input = InputPort::new(consumer, PortId::new(1));
    for (from, to) in [
        (PortRef::from(output), PortRef::from(input)),
        (PortRef::from(input), PortRef::from(output)),
    ] {
        h.advance_past_double_click();
        let drop_at = h.port_center(to);
        h.ui.press(wid::port_circle(GraphId::Main, from), PointerButton::Left);
        h.frame();
        h.ui.drag_to(drop_at);
        let held = h.frame();
        assert!(held.is_empty(), "a wire held commits nothing: {held:?}");
        assert_eq!(
            h.held().and_then(HeldGesture::snapped),
            Some(Glyph::Port(to))
        );
        h.ui.release(PointerButton::Left);
        let released = h.frame();
        assert!(
            matches!(
                released[..],
                [GraphIntent::SetInput { input: bound, to: Some(Binding::Wire(src)) }]
                    if bound == input && src == output
            ),
            "the release binds the port it snapped to, and nothing else: {released:?}"
        );
    }

    // The same gesture backwards, with the document holding the edge that release just described:
    // consumer.out0 → producer.in0 would close the loop, so the wire must not snap and the release
    // must commit nothing. The filter answers that off `Graph::admit_bind`.
    h.document_mut().graphs.main_mut().set_input_binding(
        InputPort::new(consumer, PortId::new(1)),
        Binding::wire(producer, PortId::new(1)),
    );
    let back_source = wid::port_circle(GraphId::Main, PortRef::output(consumer, PortId::new(1)));
    let back_drop_at = h.port_center(PortRef::input(producer, PortId::new(1)));
    h.advance_past_double_click();
    h.ui.press(back_source, PointerButton::Left);
    h.frame();
    h.ui.drag_to(back_drop_at);
    h.frame();
    h.ui.release(PointerButton::Left);
    let refused = h.frame();
    assert!(
        refused.is_empty(),
        "a drop that would close a cycle never snaps, so it binds nothing: {refused:?}"
    );
}

/// A wire let go over a port that another node covers lands on that node, so it binds nothing, and
/// one over its own node's covered body sets no constant; both do where nothing lies on top.
#[test]
fn a_wire_lands_on_nothing_that_another_node_covers() {
    use glam::Vec2;
    use palantir::PointerButton;

    for covered in [false, true] {
        let mut h = CanvasHarness::new(DocumentFixture::probes(3));
        let (producer, consumer, cover) = (h.node(0), h.node(1), h.node(2));
        h.prime(2);
        let output = PortRef::output(producer, PortId::new(1));
        let input = PortRef::input(consumer, PortId::new(1));
        let port = h.port_center(input);
        let body = h.ui.rect(wid::body(GraphId::Main, consumer)).unwrap();
        let on_body = Vec2::new(body.max().x - 12.0, body.max().y - 12.0);
        for (from, at) in [(output, port), (input, on_body)] {
            let placements = &mut h.document_mut().main_view.node_placements;
            let pos = placements[&consumer].pos;
            let at_cover = match (covered, from) {
                (false, _) => pos + Vec2::new(0.0, 400.0),
                (true, PortRef::Output(_)) => pos - Vec2::new(20.0, 50.0),
                (true, PortRef::Input(_)) => pos + Vec2::new(body.size.w * 0.6, 0.0),
            };
            placements.get_mut(&cover).unwrap().pos = at_cover;
            h.prime(3);
            h.advance_past_double_click();
            h.ui.press(wid::port_circle(GraphId::Main, from), PointerButton::Left);
            h.frame();
            h.ui.drag_to(at);
            h.frame();
            let over_cover = h.ui.hit_at(at).is_some_and(|hit| {
                h.ui.window()
                    .is_within(hit, wid::body(GraphId::Main, cover))
            });
            assert_eq!(over_cover, covered, "premise: {from:?}");
            h.ui.release(PointerButton::Left);
            let released = h.frame();
            let to = InputPort::new(consumer, PortId::new(1));
            let landed = match (&*released, from) {
                ([], _) => false,
                (
                    [
                        GraphIntent::SetInput {
                            input,
                            to: Some(Binding::Wire(source)),
                        },
                    ],
                    PortRef::Output(_),
                ) => {
                    assert_eq!(*input, to);
                    assert_eq!(*source, OutputPort::new(producer, PortId::new(1)));
                    true
                }
                (
                    [
                        GraphIntent::SetInput {
                            input,
                            to: Some(Binding::Const(_)),
                        },
                    ],
                    PortRef::Input(_),
                ) => {
                    assert_eq!(*input, to);
                    true
                }
                _ => panic!("{from:?}: {released:?}"),
            };
            assert_eq!(landed, !covered, "{from:?}");
        }
    }
}

/// A wire let go over the bare canvas opens the palette on it, and one over the zoom bar, which lies
/// on the canvas, opens none.
#[test]
fn a_wire_let_go_on_the_zoom_bar_opens_no_palette() {
    use glam::Vec2;
    use palantir::PointerButton;

    for on_bar in [true, false] {
        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        h.prime(2);
        let bar = h.ui.rect(wid::zoom_control(GraphId::Main));
        let at = if on_bar {
            bar.expect("the bar shows").center()
        } else {
            Vec2::new(600.0, 600.0)
        };
        let port = PortRef::output(h.node(0), PortId::new(1));
        h.ui.press(wid::port_circle(GraphId::Main, port), PointerButton::Left);
        h.frame();
        h.ui.drag_to(at);
        h.frame();
        h.ui.release(PointerButton::Left);
        assert_eq!(h.frame().len(), 0);
        assert_eq!(h.palette_open(), !on_bar);
    }
}

/// A wire stands while its node declares the port it starts from: the plain func has inputs 1 and 2
/// and output 1, and no port 9 on either side.
#[test]
fn a_wire_stands_on_a_declared_port_alone() {
    let mut fixture = DocumentFixture::default();
    let node = fixture.node_at(Vec2::ZERO);
    let ctx = GraphCtxFixture::over(fixture);
    let held = |from| WireUi::new(from, Vec2::ZERO).stands(ctx.graph_ctx());
    let port = PortId::new;
    assert!(held(PortRef::input(node, port(2))));
    assert!(held(PortRef::output(node, port(1))));
    assert!(!held(PortRef::input(node, port(9))));
    assert!(!held(PortRef::output(node, port(9))));
    assert!(!held(PortRef::output(NodeId::from_u128(9), port(1))));
}
