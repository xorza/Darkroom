use glam::Vec2;
use palantir::{Key, PointerButton, WheelDelta, ZoomFactor};
use scenarium::GraphId;

use crate::core::document::internals::DocumentFixture;
use crate::core::document::viewport::Viewport;
use crate::gui::frame::grip::Grip;
use crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::{
    Anchor, CameraGesture, HeldDrag,
};
use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
use crate::gui::pane::graph_ui::wid;

/// Esc on a held pan puts the camera back where the pan latched, at the zoom it has now, and ends
/// the pan; with no pan in flight it does nothing.
#[test]
fn esc_puts_a_held_pan_back_where_it_latched() {
    let mut camera = CameraGesture::default();
    let now = Viewport {
        pan: Vec2::new(130.0, 28.0),
        zoom: 2.0,
    };
    assert!(camera.taken_back(now).is_none(), "nothing to cancel");

    let start = Vec2::new(100.0, 40.0);
    camera.held = Some(HeldDrag {
        graph: GraphId::Main,
        grip: Grip::Canvas(PointerButton::Middle),
        from: Anchor::Pan(start),
        left: now,
    });
    assert_eq!(
        camera.taken_back(now),
        Some(Viewport {
            pan: start,
            zoom: 2.0
        })
    );
    assert!(camera.held.is_none(), "the pan is over");
}

fn camera(h: &CanvasHarness) -> Viewport {
    h.document().main_view.viewport
}

/// A pan measures from its latch rather than integrating: start + the new total (130, 28), not the
/// last frame's result plus the new travel (140, 23).
#[test]
fn a_pan_drag_measures_from_its_latch() {
    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.document_mut().main_view.viewport.pan = Vec2::new(100.0, 40.0);
    h.prime(2);
    let from = Vec2::new(600.0, 600.0);
    h.ui.press(from, PointerButton::Middle);
    h.frame_applied();
    for (travel, pan) in [
        (Vec2::new(10.0, -5.0), Vec2::new(110.0, 35.0)),
        (Vec2::new(30.0, -12.0), Vec2::new(130.0, 28.0)),
    ] {
        h.ui.drag_to(from + travel);
        h.frame_applied();
        assert_eq!(camera(&h), Viewport { pan, zoom: 1.0 });
    }
}

/// What a wheel, a pinch and a touchpad do during a held pan stays: the next frame pans on from it. A
/// drag of 100 px zoomed by 1.05 about (600, 600), by a pinch or a notch up, gives
/// (600 − 500 · 1.05, 600 − 600 · 1.05) = (75, −30), and one more px (76, −30); 40 px scrolled then
/// stay beside the drag, (76, 10). Within 1e-3, as 1.05 is not an f32. Esc takes the drag's 101 px
/// back and keeps the rest.
#[test]
fn a_scroll_during_a_pan_stays() {
    let expect = |h: &mut CanvasHarness, want: Vec2| {
        h.frame_applied();
        let pan = camera(h).pan;
        assert!((pan - want).abs().max_element() < 1e-3, "{pan} not {want}");
    };
    let (from, to) = (Vec2::new(500.0, 600.0), Vec2::new(600.0, 600.0));
    for wheel in [false, true] {
        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        h.prime(2);
        h.ui.press(from, PointerButton::Middle);
        h.ui.drag_to(to);
        expect(&mut h, Vec2::new(100.0, 0.0));
        if wheel {
            h.ui.scroll(to, WheelDelta::notches(Vec2::new(0.0, -1.0)));
        } else {
            h.ui.pinch(to, ZoomFactor::new(1.05).unwrap());
        }
        expect(&mut h, Vec2::new(75.0, -30.0));
        let on = to + Vec2::X;
        h.ui.drag_to(on);
        expect(&mut h, Vec2::new(76.0, -30.0));
        h.ui.scroll(on, WheelDelta::pixels(Vec2::new(0.0, -40.0)));
        expect(&mut h, Vec2::new(76.0, 10.0));
        expect(&mut h, Vec2::new(76.0, 10.0));
        h.ui.key(Key::Escape);
        expect(&mut h, Vec2::new(-25.0, 10.0));
        assert_eq!(camera(&h).zoom, 1.05);
    }
}

/// What a touchpad does during a held zoom drag stays. In a 1200 × 800 pane, 200 px down halve the
/// zoom from 1 at pan (0, 0) to 0.5 at (300, 200). 40 px scrolled up put the pan at 240, and the
/// drag goes on from there: its anchor is the camera at twice that zoom about the center, pan
/// 400 − (400 − 240) · 2 = 80. Esc leaves that one.
#[test]
fn a_scroll_during_a_zoom_drag_stays() {
    let at = |x: f32, y: f32, zoom: f32| Viewport {
        pan: Vec2::new(x, y),
        zoom,
    };
    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    assert_eq!(h.pane_size(), Vec2::new(1200.0, 800.0), "premise");
    let from =
        h.ui.rect(wid::zoom_control(GraphId::Main))
            .expect("the zoom control shows")
            .center();
    let to = from - Vec2::new(200.0, 0.0);
    h.ui.press(from, PointerButton::Left);
    h.ui.drag_to(to);
    h.frame_applied();
    assert_eq!(camera(&h), at(300.0, 200.0, 0.5));
    h.ui.scroll(to, WheelDelta::pixels(Vec2::new(0.0, -40.0)));
    h.frame_applied();
    assert_eq!(camera(&h), at(300.0, 240.0, 0.5));
    h.ui.drag_to(to + Vec2::ONE);
    h.frame_applied();
    assert_eq!(camera(&h), at(300.0, 240.0, 0.5), "the same x − y");
    h.ui.key(Key::Escape);
    h.frame_applied();
    assert_eq!(camera(&h), at(0.0, 80.0, 1.0));
    assert!(h.gestures().camera.graph().is_none());
}

/// A wheel's zoom during a held zoom drag stays, and the drag goes on from it. 200 px down halve the
/// zoom to 0.5 at (300, 200), and a notch up about the pointer makes it 0.525. The same x − y keeps
/// that camera, and Esc leaves it at twice the zoom about the pane's center. Within 1e-3, as 1.05 is
/// not an f32.
#[test]
fn a_wheel_zoom_during_a_zoom_drag_stays() {
    let expect = |h: &mut CanvasHarness, want: Viewport| {
        h.frame_applied();
        let got = camera(h);
        assert!(
            got.pan.distance(want.pan) < 1e-3 && (got.zoom - want.zoom).abs() < 1e-6,
            "{got:?} not {want:?}"
        );
    };
    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    let from =
        h.ui.rect(wid::zoom_control(GraphId::Main))
            .expect("the zoom control shows")
            .center();
    let to = from - Vec2::new(200.0, 0.0);
    h.ui.press(from, PointerButton::Left);
    h.ui.drag_to(to);
    h.frame_applied();
    h.ui.scroll(to, WheelDelta::notches(Vec2::new(0.0, -1.0)));
    let wheeled = Viewport {
        pan: to - (to - Vec2::new(300.0, 200.0)) * 1.05,
        zoom: 0.525,
    };
    expect(&mut h, wheeled);
    h.ui.drag_to(to + Vec2::ONE);
    expect(&mut h, wheeled);
    h.ui.key(Key::Escape);
    let center = h.pane_size() * 0.5;
    expect(
        &mut h,
        Viewport {
            pan: center - (center - wheeled.pan) * 2.0,
            zoom: 1.05,
        },
    );
}

/// A camera command during a held drag stays. A pan by 100 px in a 1200 × 800 pane puts the world's
/// (500, 400) at the center; Zoom In keeps it there at √2, a still pointer leaves the camera alone,
/// and one more px of drag pans on by one. A zoom drag ends on the command.
#[test]
fn a_held_drag_goes_on_from_where_a_command_put_the_camera() {
    use std::f32::consts::SQRT_2;

    use crate::gui::frame::canvas_action::CanvasAction;
    use crate::gui::frame::view_framing::{ViewFraming, ZoomStep};

    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    let pane = h.pane_size();
    assert_eq!(pane, Vec2::new(1200.0, 800.0), "premise");
    h.ui.press(Vec2::new(600.0, 600.0), PointerButton::Middle);
    h.frame_applied();
    h.ui.drag_to(Vec2::new(700.0, 600.0));
    h.frame_applied();
    assert_eq!(camera(&h).pan, Vec2::new(100.0, 0.0));
    h.asks
        .push(CanvasAction::Frame(ViewFraming::Step(ZoomStep::In)));
    h.frame_applied();
    h.frame_applied();
    let zoomed = camera(&h);
    assert_eq!(zoomed.zoom, SQRT_2);
    let center = zoomed.to_world(pane * 0.5);
    assert!(
        center.distance(Vec2::new(500.0, 400.0)) < 1e-3,
        "{center:?}"
    );
    h.ui.drag_to(Vec2::new(701.0, 600.0));
    h.frame_applied();
    let on = camera(&h).pan - zoomed.pan;
    assert!(on.distance(Vec2::X) < 1e-3, "{on:?}");
    assert_eq!(camera(&h).zoom, SQRT_2);

    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    let from =
        h.ui.rect(wid::zoom_control(GraphId::Main))
            .expect("the zoom control shows")
            .center();
    h.ui.press(from, PointerButton::Left);
    h.frame_applied();
    h.ui.drag_to(from + Vec2::new(200.0, 0.0));
    h.frame_applied();
    assert_eq!(camera(&h).zoom, 2.0, "premise: 200 px double it");
    h.asks.push(CanvasAction::Frame(ViewFraming::Actual));
    h.frame_applied();
    for x in [200.0, 210.0] {
        h.ui.drag_to(from + Vec2::new(x, 0.0));
        h.frame_applied();
        assert_eq!(camera(&h).zoom, 1.0);
    }
}
