use glam::Vec2;
use palantir::{Key, Modifiers, PointerButton, WheelDelta, ZoomFactor};
use scenarium::{InputPort, OutputPort, PortId};

use crate::core::document::internals::DocumentFixture;
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::gui::pane::graph_ui::gesture::group_drag;
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

/// A drag on a node body moves that node, by the pointer's travel. The frame that latches it
/// moves the node, and so does each later step; a frame with none moves nothing.
#[test]
fn a_body_drag_moves_the_node_by_the_pointers_travel() {
    let mut h = CanvasHarness::new(DocumentFixture::probes(2));
    let (dragged, bystander) = (h.node(0), h.node(1));
    let start = h.document().main_view.node_placements[&dragged].pos;
    h.prime(2);

    let grab = h.node_center(dragged);
    h.ui.press(grab, PointerButton::Left);
    h.frame();
    let travel = Vec2::new(37.0, -21.0);
    h.ui.drag_to(grab + travel);
    let latched = h.frame();
    assert_eq!(moved(&h.frame()), None, "a still pointer moves nothing");
    let intents = latched;
    let (members, offset) = moved(&intents)
        .unwrap_or_else(|| panic!("a body drag must emit a MoveSelection: {intents:?}"));
    // Target = press-frame position + cumulative travel; the grab selected only the dragged node.
    assert_eq!(
        (members, offset),
        (
            &[DragStart {
                item: ItemId::Node(dragged),
                pos: start
            }][..],
            travel
        ),
        "the drag moves only the grabbed node, from its start by the travel"
    );
    assert!(
        !members
            .iter()
            .any(|member| member.item == ItemId::Node(bystander)),
        "an unselected neighbour is not dragged along"
    );

    // Esc puts the node back where the drag latched it and ends the drag: the pointer still held
    // moves nothing after.
    h.ui.key(Key::Escape);
    let cancelled = h.frame();
    assert_eq!(
        moved(&cancelled).map(|(_, offset)| offset),
        Some(Vec2::ZERO),
        "a cancel returns the members to their start: {cancelled:?}"
    );
    h.ui.drag_to(grab + travel * 2.0);
    let after = h.frame();
    assert_eq!(
        moved(&after),
        None,
        "a cancelled drag moves nothing: {after:?}"
    );
}

/// The item stays under the pointer while the camera moves below it: a pan of (0, −100) under a
/// still pointer is 100 more world units of travel, in the frame of the scroll; a zoom about the
/// pointer is none, and past it 50 px are 25 world units at zoom 2. A scroll in the frame the drag
/// latches counts too.
#[test]
fn a_dragged_node_stays_under_the_pointer_as_the_camera_moves() {
    let drag = |h: &mut CanvasHarness| {
        h.prime(2);
        let node = h.node(0);
        let grab = h.node_center(node).round();
        h.ui.press(grab, PointerButton::Left);
        h.frame_applied();
        h.ui.drag_to(grab + Vec2::new(50.0, 0.0));
        (node, grab)
    };
    let pos = |h: &CanvasHarness, node| h.document().main_view.node_placements[&node].pos;
    let scroll_100_down = |h: &mut CanvasHarness, at: Vec2| {
        h.ui.scroll(at, WheelDelta::pixels(Vec2::new(0.0, 100.0)));
    };

    for scrolled_at_latch in [false, true] {
        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let start = pos(&h, h.node(0));
        let (node, grab) = drag(&mut h);
        if !scrolled_at_latch {
            h.frame_applied();
            assert_eq!(pos(&h, node) - start, Vec2::new(50.0, 0.0));
        }
        scroll_100_down(&mut h, grab + Vec2::new(50.0, 0.0));
        h.frame_applied();
        assert_eq!(h.document().main_view.viewport.pan, Vec2::new(0.0, -100.0));
        assert_eq!(pos(&h, node) - start, Vec2::new(50.0, 100.0));
    }

    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    let start = pos(&h, h.node(0));
    let (node, grab) = drag(&mut h);
    h.frame_applied();
    h.ui.pinch(grab + Vec2::new(50.0, 0.0), ZoomFactor::new(2.0).unwrap());
    h.frame_applied();
    assert_eq!(h.document().main_view.viewport.zoom, 2.0);
    assert_eq!(pos(&h, node) - start, Vec2::new(50.0, 0.0));
    h.ui.drag_to(grab + Vec2::new(100.0, 0.0));
    h.frame_applied();
    assert_eq!(pos(&h, node) - start, Vec2::new(75.0, 0.0));
}

/// The selection a grab makes joins the drag's one undo entry: one Ctrl+Z takes back both, and Esc
/// takes back both while the pointer holds.
#[test]
fn a_grab_selects_and_moves_in_one_undo_entry() {
    let mut h = CanvasHarness::new(DocumentFixture::probes(2));
    let dragged = h.node(0);
    let start = h.document().main_view.node_placements[&dragged].pos;
    h.prime(2);
    let selected = |h: &CanvasHarness| h.document().main_view.selected.len();
    let pos = |h: &CanvasHarness| h.document().main_view.node_placements[&dragged].pos;
    let grab = h.node_center(dragged);
    let (first, second) = (Vec2::new(40.0, 0.0), Vec2::new(90.0, 30.0));

    h.ui.press(grab, PointerButton::Left);
    h.frame_applied();
    h.ui.drag_to(grab + first);
    h.frame_applied();
    assert_eq!((selected(&h), pos(&h)), (1, start + first), "the latch");
    h.ui.drag_to(grab + second);
    h.frame_applied();
    assert_eq!(
        (selected(&h), pos(&h)),
        (1, start + second),
        "a later frame"
    );
    h.ui.release(PointerButton::Left);
    h.frame_applied();

    let _ = h.shell.session.open.undo();
    assert_eq!(
        (selected(&h), pos(&h)),
        (0, start),
        "one undo takes back both"
    );

    h.ui.press(grab, PointerButton::Left);
    h.frame_applied();
    h.ui.drag_to(grab + first);
    h.frame_applied();
    h.ui.key(Key::Escape);
    h.frame_applied();
    assert_eq!((selected(&h), pos(&h)), (0, start), "Esc takes back both");
}

/// Esc cancels what is in flight, and deselects only when nothing was: a first Esc during a drag
/// of the selection ends the drag and keeps the selection, and a second clears it. Deselect is a
/// command, so Ctrl+Esc with nothing in flight leaves the selection.
#[test]
fn esc_cancels_a_drag_before_it_deselects() {
    let mut h = CanvasHarness::new(DocumentFixture::probes(2));
    // An Esc would give a filled window back first.
    h.shell
        .commit(DocumentRequest::Navigate(Navigation::Fill(None)));
    let dragged = h.node(0);
    h.document_mut().main_view.selected = [dragged].map(ItemId::Node).into_iter().collect();
    h.prime(2);

    let grab = h.node_center(dragged);
    h.ui.press(grab, PointerButton::Left);
    h.frame();
    h.ui.drag_to(grab + Vec2::new(40.0, 0.0));
    h.frame();
    h.frame();

    h.ui.key(Key::Escape);
    let first = h.frame();
    assert!(
        matches!(first[..], [GraphIntent::MoveSelection { offset, .. }] if offset == Vec2::ZERO),
        "the first Esc only puts the drag back: {first:?}"
    );
    h.ui.release(PointerButton::Left);
    h.frame();

    h.ui.hold_modifiers(Modifiers::CTRL);
    h.ui.key(Key::Escape);
    let chord = h.frame();
    assert!(chord.is_empty(), "Ctrl+Esc deselects nothing: {chord:?}");
    h.ui.hold_modifiers(Modifiers::default());
    h.frame();

    h.ui.key(Key::Escape);
    let second = h.frame();
    assert!(
        matches!(second[..], [GraphIntent::SetSelection { ref to }] if to.is_empty()),
        "the second Esc deselects: {second:?}"
    );
}

fn moved(intents: &[GraphIntent]) -> Option<(&[DragStart], Vec2)> {
    intents.iter().find_map(|intent| match intent {
        GraphIntent::MoveSelection {
            members, offset, ..
        } => Some((&**members, *offset)),
        _ => None,
    })
}

/// A drag of `a` and `b` takes `inner`, whose one wire runs `a → b`, after them at its position,
/// and leaves `outer`, which also holds `a → c` to `c` outside the drag. A selected tie among the
/// members is not added twice.
#[test]
fn a_drag_of_two_nodes_takes_the_tie_between_them() {
    let mut fixture = DocumentFixture::default();
    let [a, b, c] = [0.0, 220.0, 440.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
    let ab = fixture.wire(
        OutputPort::new(a, PortId::new(1)),
        InputPort::new(b, PortId::new(1)),
    );
    let ac = fixture.wire(
        OutputPort::new(a, PortId::new(1)),
        InputPort::new(c, PortId::new(1)),
    );
    let inner = fixture.tie(Vec2::new(110.0, 30.0), [ab]);
    fixture.tie(Vec2::new(200.0, 60.0), [ab, ac]);
    let view = &fixture.document.main_view;
    let start = |item, pos| DragStart { item, pos };
    let nodes = vec![
        start(ItemId::Node(a), Vec2::ZERO),
        start(ItemId::Node(b), Vec2::new(220.0, 0.0)),
    ];
    let inner_start = start(ItemId::Tie(inner), Vec2::new(110.0, 30.0));
    assert_eq!(
        *group_drag::with_inner_ties(view, nodes.clone()),
        [nodes[0], nodes[1], inner_start]
    );
    let with_selected_tie = vec![nodes[0], inner_start, nodes[1]];
    assert_eq!(
        *group_drag::with_inner_ties(view, with_selected_tie.clone()),
        *with_selected_tie,
        "a member already in the drag stays where it is, once"
    );
}
