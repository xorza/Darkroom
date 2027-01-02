use glam::Vec2;
use palantir::{ColorScheme, Key, PointerButton, WidgetId};
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DataType, FuncId, GhostBinding, GraphId, InputDecl,
    InputPort, InputState, Interface, Node, OutputDecl, PortId, internals,
};

use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::port_ref::PortRef;
use crate::core::document::tab_ref::TabRef;
use crate::gui::app::session::test_internals::SessionHarness;
use crate::gui::pane::graph_ui::scene::detail_level::DetailLevel;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::pane::graph_ui::wid;
use crate::gui::theme::Theme;

/// At the title level a node's words are laid out and not painted, so its body reads the
/// standing title alone, once, and a driver locator finds none of the hidden words. At full
/// detail the body reads its own words, its input's empty field and its footer, the title being
/// the header's own listed widget. Zoom 0.25 lands 14 px body text at 3.5 px, under the 6 px the
/// title level starts at.
#[test]
fn a_node_at_the_title_level_reads_its_title_alone() {
    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    let body = wid::body(GraphId::Main, h.node(0));
    let body_text = |h: &CanvasHarness| {
        h.ui.widgets(None)
            .into_iter()
            .find(|widget| widget.id == body)
            .expect("the body is listed")
            .text
    };
    h.prime(2);
    assert_eq!(body_text(&h), "\u{2014} Not run");

    let zoom = 0.25;
    assert_eq!(
        DetailLevel::at(zoom, Theme::new(ColorScheme::Dark).font.body),
        DetailLevel::Title
    );
    h.document_mut().main_view.viewport.zoom = zoom;
    h.prime(2);
    assert_eq!(body_text(&h), "probe");
    assert!(
        h.ui.widgets(Some("Not run")).is_empty(),
        "no widget reads the hidden footer"
    );

    // Out of view and back in one step, the title stands in the first frame that shows the node.
    h.document_mut().main_view.viewport.pan.x = -6000.0;
    h.prime(2);
    assert_eq!(h.ui.rect(body), None);
    h.document_mut().main_view.viewport.pan.x = 0.0;
    h.frame();
    assert_eq!(body_text(&h), "probe");
}

/// A locked compound's nodes offer no edit the gate would refuse: the disable button, the title's
/// rename, the cache rows but Clear cache, and the port rows' menus are disabled, and a double click
/// on a port or a ghost row asks for nothing. Unlocked, each of them edits. The pair is wired, the
/// consumer's ghost input 9 keeping a 5.
#[test]
fn a_read_only_compounds_nodes_offer_no_edit() {
    let id = CompoundId::from_u128(1);
    let graph = GraphId::Compound(id);
    let mut fixture = DocumentFixture::default();
    // The producer is a sink, which can be disabled; the consumer is pure, which can be cached.
    let sink = fixture.plain_node();
    let pure = internals::stub_func(FuncId::unique(), "pure")
        .pure()
        .input(1, InputDecl::optional("a", DataType::Int))
        .input(2, InputDecl::optional("b", DataType::Int))
        .output(1, OutputDecl::new("out", DataType::Int))
        .build();
    fixture.library.add(pure.clone());
    let mut compound = Compound::new("Held", Interface::default());
    let producer = compound.graph.add(sink);
    let consumer = compound.graph.add(Node::from(&pure));
    let input = InputPort::new(consumer, PortId::new(1));
    let ghost = InputPort::new(consumer, PortId::new(9));
    compound
        .graph
        .set_input_binding(input, Binding::wire(producer, PortId::new(1)));
    compound.graph.set_input_state(
        ghost,
        InputState::Ghost(GhostBinding::from(Binding::Const(ConstValue::Int(5)))),
    );
    insert_compound(&mut fixture.document, id, compound);
    let view = &mut fixture.document.sides.get_mut(&id).unwrap().view;
    // The boundary nodes, wherever their ids put them in the row, clear of the pair.
    for placement in view.node_placements.values_mut() {
        placement.pos.y = 500.0;
    }
    for (node, x) in [(producer, 40.0), (consumer, 340.0)] {
        view.node_placements.get_mut(&node).unwrap().pos = Vec2::new(x, 40.0);
    }
    let mut h = SessionHarness::new(fixture.with_tab(TabRef::Graph(graph)));
    let dot = wid::port_circle(graph, PortRef::from(input));
    let ghost_dot = wid::ghost_port(graph, PortRef::from(ghost));

    for locked in [true, false] {
        let cleared = !locked;
        let side = h
            .shell
            .session
            .open
            .document_mut()
            .sides
            .get_mut(&id)
            .unwrap();
        side.marks.locked = locked;
        h.prime(3);
        let disabled = |h: &SessionHarness, wid: WidgetId| {
            let widgets = h.ui.widgets(None);
            let shown = widgets.iter().find(|widget| widget.id == wid);
            shown.map(|widget| widget.disabled)
        };
        h.ui.hover(wid::rename(graph, producer));
        h.prime(2);
        let disable = wid::of_node("disable_button", graph, producer);
        assert_eq!(disabled(&h, disable), Some(locked), "disable");
        h.ui.hover(wid::rename(graph, consumer));
        h.prime(2);
        let inspect = wid::inspect_button(graph, consumer);
        assert_eq!(disabled(&h, inspect), Some(false), "inspect");

        let menu = |h: &mut SessionHarness, at: WidgetId, button| {
            // An input's dot hangs half off its node, over the canvas: a point well inside.
            let at =
                h.ui.rect(at)
                    .unwrap_or_else(|| panic!("{at:?} shows"))
                    .center()
                    + Vec2::new(4.0, 0.0);
            h.ui.press(at, button);
            h.frame();
            h.ui.release(button);
            h.prime(3);
        };
        let rows = |h: &SessionHarness, labels: &[&str]| -> Vec<bool> {
            let widgets = h.ui.widgets(None);
            let row = |label: &&str| {
                let row = widgets.iter().find(|widget| widget.text == *label);
                row.unwrap_or_else(|| {
                    let texts: Vec<_> = widgets.iter().map(|widget| &widget.text).collect();
                    panic!("no row {label:?} in {texts:?}")
                })
                .disabled
            };
            labels.iter().map(row).collect()
        };
        let close = |h: &mut SessionHarness| {
            h.ui.key(Key::Escape);
            h.prime(2);
        };
        menu(
            &mut h,
            wid::of_node("cache_button", graph, consumer),
            PointerButton::Left,
        );
        assert_eq!(
            rows(&h, &["Always keep in RAM", "Save to disk", "Clear cache"]),
            [locked, locked, false]
        );
        close(&mut h);
        menu(&mut h, dot, PointerButton::Right);
        assert_eq!(rows(&h, &["Set constant", "Clear binding"]), [locked; 2]);
        close(&mut h);
        menu(&mut h, ghost_dot, PointerButton::Right);
        assert_eq!(rows(&h, &["Move to b", "Clear"]), [locked; 2]);
        close(&mut h);

        for (at, port) in [(dot, input), (ghost_dot, ghost)] {
            let at = h.ui.rect(at).expect("it shows").center() + Vec2::new(4.0, 0.0);
            h.ui.advance_past_double_click();
            let mut reported = Vec::new();
            for _ in 0..2 {
                h.ui.click(at);
                reported.extend(h.frame());
            }
            h.shell.drain();
            reported.extend(h.frame());
            assert!(
                reported.is_empty(),
                "the gate refused nothing: {reported:?}"
            );
            let graphs = &h.shell.session.open.document().graphs;
            let state = graphs.graph(graph).input_state(port);
            assert_eq!(state == InputState::Unbound, cleared, "{port:?}");
        }
    }
}
