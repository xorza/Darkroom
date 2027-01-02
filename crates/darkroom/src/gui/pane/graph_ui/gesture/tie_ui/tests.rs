use common::Libm;
use glam::Vec2;
use palantir::{Modifiers, PointerButton};
use scenarium::{GraphId, InputPort, NodeId, OutputPort, PortId};

use crate::core::document::internals::DocumentFixture;
use crate::core::document::item_id::ItemId;
use crate::core::document::port_ref::PortRef;
use crate::core::document::tie::TieId;
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::gui::pane::graph_ui::draw::tie::band::BandAxes;
use crate::gui::pane::graph_ui::gesture::gestures::HeldGesture;
use crate::gui::pane::graph_ui::gesture::tie_ui::knob_drag::{AngleSnap, knob_angle};
use crate::gui::pane::graph_ui::gesture::tie_ui::{preview, release};
use crate::gui::pane::graph_ui::probe::stroke_probe::TieMarks;
use crate::gui::pane::graph_ui::probe::tie_line::{TieCrossing, WireCrossing};
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::pane::graph_ui::wid;

fn held(ctrl: bool, shift: bool) -> Modifiers {
    let mut mods = Modifiers::NONE;
    mods.set(Modifiers::CTRL, ctrl);
    mods.set(Modifiers::SHIFT, shift);
    mods
}

/// A drag on bare canvas latches the gesture its chord names: RMB-drag and Ctrl+LMB-drag the
/// breaker, Shift+RMB-drag and Ctrl+Shift+LMB-drag the tie line, and Shift+LMB-drag still the band
/// selection, which Shift extends.
#[test]
fn the_tie_line_is_the_breakers_chord_plus_shift() {
    #[derive(Debug, PartialEq)]
    enum Latched {
        Breaker,
        TieLine,
        Band,
    }
    let cases = [
        (PointerButton::Right, held(false, false), Latched::Breaker),
        (PointerButton::Right, held(false, true), Latched::TieLine),
        (PointerButton::Left, held(true, false), Latched::Breaker),
        (PointerButton::Left, held(true, true), Latched::TieLine),
        (PointerButton::Left, held(false, true), Latched::Band),
    ];
    for (button, modifiers, want) in cases {
        let mut h = CanvasHarness::new(DocumentFixture::default());
        h.prime(2);
        h.ui.hold_modifiers(modifiers);
        h.ui.press(Vec2::new(300.0, 300.0), button);
        h.frame();
        h.ui.drag_to(Vec2::new(340.0, 380.0));
        h.frame();
        let latched = [
            (
                matches!(h.held(), Some(HeldGesture::Cut(_))),
                Latched::Breaker,
            ),
            (
                matches!(h.held(), Some(HeldGesture::Tie(_))),
                Latched::TieLine,
            ),
            (
                matches!(h.held(), Some(HeldGesture::Band(_))),
                Latched::Band,
            ),
        ]
        .into_iter()
        .filter_map(|(on, which)| on.then_some(which))
        .collect::<Vec<_>>();
        assert_eq!(latched, [want], "{button:?} with {modifiers:?}");
    }
}

/// Two plain nodes on the left whose outputs feed two plain nodes on the right, each output to two
/// inputs: four wires between x 240 and 700, which a line down x 470 crosses.
struct Crossed {
    h: CanvasHarness,
    wires: [WireKey; 4],
    x: f32,
}

fn crossed(tie_first: bool) -> Crossed {
    let mut fixture = DocumentFixture::default();
    let [left_a, left_b] = [40.0, 300.0].map(|y| fixture.node_at(Vec2::new(40.0, y)));
    let [right_a, right_b] = [40.0, 300.0].map(|y| fixture.node_at(Vec2::new(700.0, y)));
    let wires = [
        (left_a, right_a, 1),
        (left_a, right_b, 2),
        (left_b, right_a, 2),
        (left_b, right_b, 1),
    ]
    .map(|(from, to, input)| {
        fixture.wire(
            OutputPort::new(from, PortId::new(1)),
            InputPort::new(to, PortId::new(input)),
        )
    });
    if tie_first {
        fixture.tie(Vec2::ZERO, [wires[0]]);
    }
    let mut h = CanvasHarness::new(fixture);
    h.prime(3);
    let output = h.port_center(PortRef::from(OutputPort::new(left_a, PortId::new(1))));
    let input = h.port_center(PortRef::from(InputPort::new(right_a, PortId::new(1))));
    let x = f32::midpoint(output.x, input.x);
    Crossed { h, wires, x }
}

/// Draws a Shift+RMB tie line from `from` to `to` and releases it, returning the release frame's
/// intents.
fn tie_line(h: &mut CanvasHarness, from: Vec2, to: Vec2) -> Vec<GraphIntent> {
    h.ui.hold_modifiers(held(false, true));
    h.ui.press(from, PointerButton::Right);
    h.frame();
    h.ui.drag_to(from + (to - from).normalize() * 6.0);
    h.frame();
    h.ui.drag_to(to);
    h.frame();
    h.frame();
    h.ui.release(PointerButton::Right);
    h.frame()
}

/// A line down `x` across all four wires ties them into one new tie, each at its only piece,
/// placed at the mean of the crossings, which all lie on the line, and selects it.
#[test]
fn a_line_across_wires_ties_them() {
    let Crossed { mut h, wires, x } = crossed(false);
    let top = h.screen(Vec2::ZERO).y;
    let intents = tie_line(&mut h, Vec2::new(x, top + 5.0), Vec2::new(x, 790.0));
    let [
        GraphIntent::TieWires {
            tie,
            pos,
            wires: tied,
        },
        GraphIntent::SetSelection { to },
    ] = &*intents
    else {
        panic!("a tie line ties and selects: {intents:?}");
    };
    assert_eq!(pos.x, x, "the crossings lie on the line");
    let mut tied: Vec<RouteInsert> = tied.clone();
    tied.sort_by_key(|insert| insert.wire);
    let mut want = wires.map(|wire| RouteInsert { wire, at: 0 });
    want.sort_by_key(|insert| insert.wire);
    assert_eq!(tied, want);
    assert_eq!(*to, [ItemId::Tie(*tie)].into_iter().collect());
}

/// A line across a tie and wires joins the others to that tie, leaving out the wire it holds, and
/// selects it. The line slants, as a band across level strands stands upright.
#[test]
fn a_line_across_a_tie_joins_it() {
    let Crossed { mut h, wires, x } = crossed(true);
    let tie = *h.document().main_view.ties.keys().next().unwrap();
    let center = Vec2::new(x, 250.0);
    h.document_mut().main_view.ties.get_mut(&tie).unwrap().pos = center;
    h.frame();
    let at = h.screen(center);
    let intents = tie_line(
        &mut h,
        at - Vec2::new(15.0, 150.0),
        at + Vec2::new(15.0, 150.0),
    );
    let [
        GraphIntent::JoinTie {
            tie: joined,
            wires: added,
        },
        GraphIntent::SetSelection { to },
    ] = &*intents
    else {
        panic!("a line across a tie joins it: {intents:?}");
    };
    assert_eq!(*joined, tie);
    assert!(
        added
            .iter()
            .all(|insert| insert.wire != wires[0] && insert.at == 0),
        "the tie's own wire is left out: {added:?}"
    );
    assert_eq!(added.len(), 3, "the three other wires join: {added:?}");
    assert_eq!(*to, [ItemId::Tie(tie)].into_iter().collect());
}

/// A line joins the tie it crossed though the canvas panned it out of view before the release.
#[test]
fn a_line_joins_a_tie_that_scrolled_out_of_view() {
    let Crossed { mut h, x, .. } = crossed(true);
    let tie = *h.document().main_view.ties.keys().next().unwrap();
    let center = Vec2::new(x, 250.0);
    h.document_mut().main_view.ties.get_mut(&tie).unwrap().pos = center;
    h.frame();
    let at = h.screen(center);
    h.ui.hold_modifiers(held(false, true));
    h.ui.press(at - Vec2::new(150.0, 0.0), PointerButton::Right);
    h.frame();
    h.ui.drag_to(at + Vec2::new(150.0, 0.0));
    h.frame();
    h.document_mut().main_view.viewport.pan.x -= 700.0;
    h.frame();
    assert_eq!(h.ui.rect(wid::tie_body(GraphId::Main, tie)), None);
    h.ui.release(PointerButton::Right);
    let intents = h.frame();
    assert!(
        matches!(&*intents, [GraphIntent::JoinTie { tie: joined, .. }, _] if *joined == tie),
        "{intents:?}"
    );
}

/// A flick is one move in one frame: the line runs from the press, so it ties what it passed.
#[test]
fn a_flick_across_wires_ties_them() {
    let Crossed { mut h, x, .. } = crossed(false);
    let top = h.screen(Vec2::ZERO).y;
    h.ui.hold_modifiers(held(false, true));
    h.ui.press(Vec2::new(x, top + 5.0), PointerButton::Right);
    h.ui.drag_to(Vec2::new(x, 790.0));
    h.frame();
    h.ui.release(PointerButton::Right);
    let intents = h.frame();
    assert!(
        matches!(
            &*intents,
            [GraphIntent::TieWires { wires, .. }, GraphIntent::SetSelection { .. }]
                if wires.len() == 4
        ),
        "{intents:?}"
    );
}

#[test]
fn a_line_across_nothing_ties_nothing() {
    let Crossed { mut h, .. } = crossed(false);
    let intents = tie_line(&mut h, Vec2::new(30.0, 760.0), Vec2::new(200.0, 790.0));
    assert!(intents.is_empty(), "{intents:?}");
}

/// The knob sets the pointer's angle about the center, from `+x` toward `+y`: at 52° it sets 52°,
/// and with Shift the nearest 15° step, 45°. Straight up is -90°, which wraps to 270°. 52° survives
/// `cos`, `sin` and `atan2` to within `1e-4`, the rounding of three `f32` steps.
#[test]
fn the_knob_turns_to_the_pointer_in_free_or_fifteen_degree_steps() {
    let (sin, cos) = 52f32.to_radians().libm_sin_cos();
    let at_52 = Vec2::new(cos, sin) * 40.0;
    assert!((knob_angle(at_52, 0.0, AngleSnap::Free) - 52.0).abs() < 1e-4);
    assert_eq!(knob_angle(at_52, 0.0, AngleSnap::Steps), 45.0);
    assert_eq!(
        knob_angle(Vec2::new(0.0, -10.0), 0.0, AngleSnap::Free),
        270.0
    );
    assert_eq!(
        knob_angle(Vec2::new(10.0, -1e-9), 0.0, AngleSnap::Steps),
        0.0
    );
}

fn one_tie(selected: bool) -> (CanvasHarness, TieId) {
    let mut fixture = DocumentFixture::default();
    let from = fixture.node_at(Vec2::new(40.0, 200.0));
    let to = fixture.node_at(Vec2::new(700.0, 200.0));
    let wire = fixture.wire(
        OutputPort::new(from, PortId::new(1)),
        InputPort::new(to, PortId::new(1)),
    );
    let tie = fixture.tie(Vec2::new(470.0, 250.0), [wire]);
    if selected {
        fixture.document.main_view.selected.insert(ItemId::Tie(tie));
    }
    let mut h = CanvasHarness::new(fixture);
    h.prime(3);
    (h, tie)
}

/// A click on a tie selects it alone, as on a node; a drag moves it alone by the pointer's travel;
/// and a band over its center sweeps it.
#[test]
fn a_tie_clicks_drags_and_sweeps_as_a_node_does() {
    let (mut h, tie) = one_tie(false);
    let center = h.screen(Vec2::new(470.0, 250.0));
    h.ui.click(center);
    let clicked = h.frame();
    assert!(
        matches!(&*clicked, [GraphIntent::SetSelection { to }] if *to == [ItemId::Tie(tie)].into_iter().collect()),
        "{clicked:?}"
    );

    let (mut h, tie) = one_tie(false);
    h.ui.press(center, PointerButton::Left);
    h.frame();
    h.ui.drag_to(center + Vec2::new(10.0, 0.0));
    h.frame();
    h.ui.drag_to(center + Vec2::new(30.0, -20.0));
    let moved = h.frame();
    let moves: Vec<_> = moved
        .iter()
        .filter_map(|intent| match intent {
            GraphIntent::MoveSelection {
                members, offset, ..
            } => Some((members.to_vec(), *offset)),
            _ => None,
        })
        .collect();
    assert_eq!(
        moves
            .last()
            .map(|(members, offset)| (members.iter().map(|m| m.item).collect::<Vec<_>>(), *offset)),
        Some((vec![ItemId::Tie(tie)], Vec2::new(30.0, -20.0))),
        "the tie drags alone, by the pointer's travel from the press: {moved:?}"
    );
    h.ui.release(PointerButton::Left);
    h.frame();

    let (mut h, tie) = one_tie(false);
    h.ui.press(Vec2::new(430.0, 600.0), PointerButton::Left);
    h.frame();
    h.ui.drag_to(Vec2::new(430.0, 590.0));
    h.frame();
    h.ui.drag_to(Vec2::new(520.0, 230.0));
    h.frame();
    h.ui.release(PointerButton::Left);
    let swept = h.frame();
    assert!(
        matches!(&*swept, [GraphIntent::SetSelection { to }] if *to == [ItemId::Tie(tie)].into_iter().collect()),
        "{swept:?}"
    );
}

/// A tie at a slant takes a press along its band alone. Ten strands turned to 45° reach 46.5 back
/// and 55.5 on along (1, 1)/√2: the upright corner of that box, (39, −33) from the center, is
/// (39 + 33)/√2 = 51 units off the band, and a drag from there sweeps; one from the center moves
/// the tie.
#[test]
fn a_press_beside_a_slanted_tie_misses_it() {
    use crate::core::document::tie::TieAngle;

    let drag = |offset: Vec2| {
        let mut fixture = DocumentFixture::default();
        let from = fixture.node_at(Vec2::new(40.0, 250.0));
        let wires: Vec<WireKey> = (0..5)
            .flat_map(|row| {
                let to = fixture.node_at(Vec2::new(900.0, 150.0 * row as f32));
                [1, 2].map(|input| {
                    fixture.wire(
                        OutputPort::new(from, PortId::new(1)),
                        InputPort::new(to, PortId::new(input)),
                    )
                })
            })
            .collect();
        let center = Vec2::new(520.0, 350.0);
        let tie = fixture.tie(center, wires);
        fixture.document.main_view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(45.0);
        let mut h = CanvasHarness::new(fixture);
        h.prime(3);
        let at = h.screen(center + offset);
        h.ui.press(at, PointerButton::Left);
        h.frame();
        h.ui.drag_to(at + Vec2::new(10.0, -10.0));
        let intents = h.frame();
        let moved = intents.iter().any(|intent| {
            matches!(
                intent,
                GraphIntent::MoveSelection { members, .. }
                    if members.iter().map(|m| m.item).eq([ItemId::Tie(tie)])
            )
        });
        (moved, matches!(h.held(), Some(HeldGesture::Band(_))))
    };
    assert_eq!(drag(Vec2::ZERO), (true, false));
    assert_eq!(drag(Vec2::new(39.0, -33.0)), (false, true));
}

/// A selected tie's knob turns the band to the pointer, each frame of the drag naming one undo
/// gesture, and a double-click frees the angle.
#[test]
fn the_knob_of_a_selected_tie_pins_and_frees_its_angle() {
    use crate::core::document::tie::TieAngle;

    let (mut h, tie) = one_tie(true);
    let knob =
        h.ui.rect(wid::tie_knob(GraphId::Main, tie))
            .expect("the widget shows")
            .center();
    h.ui.press(knob, PointerButton::Left);
    h.frame();
    h.ui.drag_to(knob + Vec2::new(0.0, 10.0));
    h.frame();
    let below = Vec2::new(470.0, 250.0) + Vec2::new(0.0, 60.0);
    h.ui.drag_to(below);
    let turned = h.frame();
    let turns: Vec<_> = turned
        .iter()
        .filter_map(|intent| match intent {
            GraphIntent::SetTieAngle { tie: turned, angle } if *turned == tie => Some(*angle),
            _ => None,
        })
        .collect();
    assert_eq!(
        turns,
        [TieAngle::Pinned(90.0)],
        "straight below the center is 90°: {turned:?}"
    );
    assert_eq!(h.gestures.len(), 1, "it joins the drag's entry");
    h.ui.release(PointerButton::Left);
    h.frame();

    // A flick turns it in the one frame it is held.
    let (mut h, tie) = one_tie(true);
    h.ui.press(wid::tie_knob(GraphId::Main, tie), PointerButton::Left);
    h.ui.drag_to(h.screen(Vec2::new(470.0, 310.0)));
    let flicked = h.frame();
    assert!(
        matches!(
            &*flicked,
            [GraphIntent::SetTieAngle { angle, .. }]
                if *angle == TieAngle::Pinned(90.0)
        ),
        "{flicked:?}"
    );
    assert_eq!(h.gestures.len(), 1);
    h.ui.release(PointerButton::Left);
    let released = h.frame();
    assert!(released.is_empty(), "{released:?}");

    let (mut h, tie) = one_tie(true);
    h.document_mut().main_view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(30.0);
    h.prime(2);
    let knob =
        h.ui.rect(wid::tie_knob(GraphId::Main, tie))
            .expect("the widget shows")
            .center();
    h.advance_past_double_click();
    h.ui.click(knob);
    h.frame();
    h.ui.click(knob);
    let freed = h.frame();
    assert!(
        freed.iter().any(|intent| matches!(
            intent,
            GraphIntent::SetTieAngle {
                angle: TieAngle::Auto,
                ..
            }
        )),
        "{freed:?}"
    );
}

fn two_wire_tie() -> (CanvasHarness, TieId, [WireKey; 2]) {
    let mut fixture = DocumentFixture::default();
    let from = fixture.node_at(Vec2::new(40.0, 200.0));
    let to = fixture.node_at(Vec2::new(700.0, 200.0));
    let wires = [1, 2].map(|input| {
        fixture.wire(
            OutputPort::new(from, PortId::new(1)),
            InputPort::new(to, PortId::new(input)),
        )
    });
    let tie = fixture.tie(Vec2::new(470.0, 250.0), wires);
    let mut h = CanvasHarness::sized(fixture, glam::UVec2::new(1200, 900));
    h.prime(3);
    (h, tie, wires)
}

/// A right-click on a tie selects it and opens its menu: a Release entry for each wire, in wire
/// order, then Pin angle, or Free angle on a pinned tie, and Remove tie. Hovering a Release entry
/// lights its strand, and each entry raises its edit: the release of its wire, a pin at the angle
/// the band stands at now, a free, and the tie's removal.
#[test]
fn the_tie_menu_releases_pins_and_removes() {
    use crate::core::document::tie::TieAngle;
    use crate::gui::pane::graph_ui::gesture::tie_ui::knob_drag::{AngleSnap, knob_angle};

    let open = |h: &mut CanvasHarness| {
        let center = h.screen(Vec2::new(470.0, 250.0));
        h.ui.right_click(center);
        let opened = h.frame();
        h.prime(2);
        (opened, h.menu_rows(center))
    };

    let (mut h, tie, mut wires) = two_wire_tie();
    wires.sort_unstable();
    let (opened, rows) = open(&mut h);
    assert!(
        matches!(&*opened, [GraphIntent::SetSelection { to }] if *to == [ItemId::Tie(tie)].into_iter().collect()),
        "the right-click selects the tie: {opened:?}"
    );
    assert_eq!(rows.len(), 4, "two releases, a pin and a removal");
    // Each entry names its rows by text: the wire from the producer's output to the consumer's
    // input, through the plain func's port names.
    let listed = h.ui.widgets(None);
    let text = |id| {
        listed
            .iter()
            .find(|widget| widget.id == id)
            .map(|widget| widget.text.clone())
            .unwrap()
    };
    assert!(
        h.document()
            .graphs
            .main()
            .iter()
            .all(|node| node.name.is_none()),
        "both plain nodes read the func's name"
    );
    let name = "plain";
    assert_eq!(
        [rows[0], rows[1], rows[2], rows[3]].map(text),
        [
            format!("Release {name}.out → {name}.a"),
            format!("Release {name}.out → {name}.b"),
            "Pin angle".to_string(),
            "Remove tie".to_string(),
        ]
    );
    h.ui.hover(h.ui.rect(rows[1]).expect("the widget shows").center());
    h.frame();
    assert_eq!(
        h.scene().lit,
        Some(wires[1]),
        "the hovered entry lights its wire"
    );

    for row in [0, 1, 3] {
        let (mut h, tie, mut wires) = two_wire_tie();
        wires.sort_unstable();
        let (_, rows) = open(&mut h);
        h.ui.click(rows[row]);
        let picked = h.frame();
        let as_wanted = match (row, &*picked) {
            (3, [GraphIntent::RemoveTie { tie: removed }]) => *removed == tie,
            (release, [GraphIntent::ReleaseWire { tie: from, wire }]) if release < 2 => {
                *from == tie && *wire == wires[release]
            }
            _ => false,
        };
        assert!(as_wanted, "row {row}: {picked:?}");
    }

    let (mut h, tie, _) = two_wire_tie();
    let (_, rows) = open(&mut h);
    let standing = knob_angle(h.scene().ties.band(tie).unwrap().axis, 0.0, AngleSnap::Free);
    h.ui.click(rows[2]);
    let pinned = h.frame();
    assert!(
        matches!(
            &*pinned,
            [GraphIntent::SetTieAngle { angle: TieAngle::Pinned(degrees), .. }]
                if *degrees == standing
        ),
        "a pin keeps the band where it stands, at {standing}°: {pinned:?}"
    );

    let (mut h, tie, _) = two_wire_tie();
    h.document_mut().main_view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(30.0);
    h.prime(2);
    let (_, rows) = open(&mut h);
    h.ui.click(rows[2]);
    let freed = h.frame();
    assert!(
        matches!(
            &*freed,
            [GraphIntent::SetTieAngle {
                angle: TieAngle::Auto,
                ..
            }]
        ),
        "a pinned tie's menu frees its angle: {freed:?}"
    );
}

/// A tie's menu names a ghost wire by what its ends show: a ghost node has no declaration to read a
/// port's name off, nor has a node whose port is gone, so a port reads by the name the wire's ghost
/// saved, else by its number.
#[test]
fn the_tie_menu_names_ghost_wires() {
    use scenarium::{
        Binding, DataType, EventPort, GhostBinding, GhostSubscription, InputState, SavedPort,
        Subscription, SubscriptionState,
    };

    let mut fixture = DocumentFixture::default();
    let from = fixture.node_at(Vec2::new(40.0, 200.0));
    let to = fixture.node_at(Vec2::new(700.0, 200.0));
    let ghost = fixture.ghost_node_at(Vec2::new(700.0, 500.0));
    let output = OutputPort::new(from, PortId::new(1));
    let mut wires = vec![fixture.wire(output, InputPort::new(to, PortId::new(1)))];
    let graph = fixture.document.graphs.main_mut();
    for (node, port, saved) in [(ghost, 1, None), (to, 9, None), (to, 8, Some("Gain"))] {
        let input = InputPort::new(node, PortId::new(port));
        let mut kept = GhostBinding::from(Binding::Wire(output));
        kept.input = saved.map(|name| SavedPort {
            name: name.to_owned(),
            data_type: DataType::Float,
        });
        graph.set_input_state(input, InputState::Ghost(kept));
        wires.push(WireKey::Data(DataWire { output, input }));
    }
    let subscription = Subscription::new(EventPort::new(from, PortId::new(4)), to);
    graph.set_subscription_state(
        subscription,
        SubscriptionState::Ghost(GhostSubscription::default()),
    );
    wires.push(WireKey::Event(subscription));
    fixture.tie(Vec2::new(470.0, 250.0), wires);
    fixture.document.validate().unwrap();
    let mut h = CanvasHarness::sized(fixture, glam::UVec2::new(1200, 900));
    h.prime(3);
    h.ui.right_click(h.screen(Vec2::new(470.0, 250.0)));
    h.prime(3);
    for label in [
        "Release plain.out \u{2192} plain.a",
        "Release plain.out \u{2192} Unnamed.#1",
        "Release plain.out \u{2192} plain.#9",
        "Release plain.out \u{2192} plain.Gain",
        "Release plain.#4 \u{2192} plain",
    ] {
        assert_eq!(h.ui.widgets(Some(label)).len(), 1, "{label}");
    }
}

/// A knob pressed off its center turns the band by the pointer's own turn, from where it stood. The
/// knob of a band at 0° stands 30 right of the center, so a press 10 below it is at atan(10/30) =
/// 18.435°, and 4 px to the right at atan(10/34) = 16.390°: a turn of −2.045°, to 357.955°, whose
/// nearest 15° step is 0°.
#[test]
fn a_knob_pressed_off_its_center_turns_from_where_it_stood() {
    use crate::core::document::tie::TieAngle;

    let turned = |modifiers: Modifiers| {
        let (mut h, tie) = one_tie(true);
        h.document_mut().main_view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(0.0);
        h.prime(2);
        let center = h.screen(Vec2::new(470.0, 250.0));
        let knob = h.ui.rect(wid::tie_knob(GraphId::Main, tie)).unwrap();
        assert_eq!(knob.center() - center, Vec2::new(30.0, 0.0), "premise");
        let press = knob.center() + Vec2::new(0.0, 10.0);
        h.ui.hold_modifiers(modifiers);
        h.ui.press(press, PointerButton::Left);
        h.frame();
        h.ui.drag_to(press + Vec2::new(4.0, 0.0));
        let turned = h.frame();
        let [
            GraphIntent::SetTieAngle {
                angle: TieAngle::Pinned(angle),
                ..
            },
        ] = turned[..]
        else {
            panic!("one turn: {turned:?}");
        };
        angle
    };
    let free = turned(Modifiers::NONE);
    assert!((free - 357.955).abs() < 0.01, "{free}");
    assert_eq!(turned(held(false, true)), 0.0);
}

/// Esc on a held knob takes the whole turn back: the angle is the one the drag found, and no entry
/// is left to undo.
#[test]
fn esc_takes_a_knobs_turn_back() {
    use palantir::Key;

    use crate::core::document::tie::TieAngle;

    let (mut h, tie) = one_tie(true);
    let before = h.document().main_view.ties[&tie].angle;
    h.ui.press(wid::tie_knob(GraphId::Main, tie), PointerButton::Left);
    h.frame_applied();
    for y in [310.0, 350.0] {
        h.ui.drag_to(h.screen(Vec2::new(470.0, y)));
        h.frame_applied();
    }
    let turned = h.document().main_view.ties[&tie].angle;
    assert_eq!(turned, TieAngle::Pinned(90.0), "premise: it turned");
    assert!(h.shell.session.open.can_undo());
    h.ui.key(Key::Escape);
    h.frame_applied();
    assert_eq!(h.document().main_view.ties[&tie].angle, before);
    assert!(!h.shell.session.open.can_undo());
    h.ui.release(PointerButton::Left);
    h.frame_applied();
    assert_eq!(h.document().main_view.ties[&tie].angle, before);
}

/// A release ties the crossed wires the graph still holds, as an undo ahead of it may have taken
/// one: a line left with none ties nothing and leaves the selection, and a crossed tie that went is
/// no target.
#[test]
fn a_release_ties_only_what_the_graph_still_holds() {
    use crate::gui::graph_ctx::test_internals::GraphCtxFixture;

    let mut fixture = DocumentFixture::default();
    let [from, to] = [40.0, 700.0].map(|x| fixture.node_at(Vec2::new(x, 200.0)));
    let input = |port| InputPort::new(to, PortId::new(port));
    let output = OutputPort::new(from, PortId::new(1));
    let held = fixture.wire(output, input(1));
    let gone = WireKey::Data(DataWire {
        output,
        input: input(2),
    });
    let ctx = GraphCtxFixture::over(fixture);
    let crossing = |wire, x: f32| WireCrossing {
        wire,
        piece: 0,
        along: x / 10.0,
        point: Vec2::new(x, 0.0),
        dir: Vec2::Y,
    };
    let released = |wires: Vec<WireCrossing>, ties: Vec<TieCrossing>| {
        let mut out = DocumentQueue::default();
        release(&TieMarks { wires, ties }, ctx.graph_ctx(), &mut out);
        out.drain().collect::<Vec<_>>()
    };
    let missing = TieCrossing {
        tie: TieId::unique(),
        along: 0.1,
    };
    assert!(released(vec![crossing(gone, 2.0)], vec![]).is_empty());
    assert!(released(vec![crossing(gone, 2.0)], vec![missing]).is_empty());
    let tied = released(
        vec![crossing(gone, 2.0), crossing(held, 6.0)],
        vec![missing],
    );
    assert!(
        matches!(
            &*tied,
            [
                DocumentRequest::Graph { intent: GraphIntent::TieWires { pos, wires, .. }, .. },
                DocumentRequest::Graph { intent: GraphIntent::SetSelection { .. }, .. },
            ] if *pos == Vec2::new(6.0, 0.0) && wires.len() == 1 && wires[0].wire == held
        ),
        "{tied:?}"
    );
}

/// A line across wires and no tie previews the band a release would put: at the mean of the
/// crossings, (2, 0) and (6, 0) give (4, 0), square to the strands, which run along y whichever way
/// each was drawn, so the band's axis is x; a line that crosses a tie previews none, as the wires
/// join that tie.
#[test]
fn a_line_previews_its_band_at_the_mean_of_its_crossings() {
    let crossing = |x: f32, dir: Vec2| WireCrossing {
        wire: WireKey::Data(DataWire {
            output: OutputPort::new(NodeId::unique(), PortId::new(1)),
            input: InputPort::new(NodeId::unique(), PortId::new(1)),
        }),
        piece: 0,
        along: x / 10.0,
        point: Vec2::new(x, 0.0),
        dir,
    };
    let mut across = TieMarks::default();
    assert_eq!(preview(&across), None, "crossing nothing");
    across.wires = vec![crossing(2.0, Vec2::Y), crossing(6.0, -Vec2::Y)];
    assert_eq!(
        preview(&across),
        Some(BandAxes::new(Vec2::new(4.0, 0.0), Vec2::Y, 2))
    );
    across.ties.push(TieCrossing {
        tie: TieId::unique(),
        along: 0.5,
    });
    assert_eq!(preview(&across), None, "the wires join the tie it crosses");
}
