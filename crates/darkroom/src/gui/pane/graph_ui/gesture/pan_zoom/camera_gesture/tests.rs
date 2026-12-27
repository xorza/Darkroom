use glam::Vec2;

use crate::core::document::viewport::Viewport;
use crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::{
    CameraGesture, Held, HeldDrag, fold_zoom,
};
use crate::gui::widgets::pan_drag;
use crate::gui::widgets::zoom_range::ZoomRange;

/// Esc on a held pan puts the camera back where the pan latched, at the zoom it has now, and ends
/// the pan; with no pan in flight it does nothing.
#[test]
fn esc_puts_a_held_pan_back_where_it_latched() {
    let mut camera = CameraGesture::default();
    let now = Viewport {
        pan: Vec2::new(130.0, 28.0),
        zoom: 2.0,
    };
    assert!(camera.cancel(now).is_none(), "nothing to cancel");

    let start = Vec2::new(100.0, 40.0);
    camera.held = Some(HeldDrag {
        drag: Held::Pan(start),
        left: now,
    });
    assert_eq!(
        camera.cancel(now),
        Some(Viewport {
            pan: start,
            zoom: 2.0
        })
    );
    assert!(camera.held.is_none(), "the pan is over");
}

/// A pan measures from its latch rather than integrating: start + the new total (130, 28), not the
/// last frame's result plus the new delta (140, 23).
#[test]
fn a_pan_drag_measures_from_its_latch() {
    let start = Vec2::new(100.0, 40.0);
    let mut anchor = start;
    let mut v = Viewport {
        pan: start,
        zoom: 1.0,
    };
    for (delta, pan) in [
        (Vec2::new(10.0, -5.0), Vec2::new(110.0, 35.0)),
        (Vec2::new(30.0, -12.0), Vec2::new(130.0, 28.0)),
    ] {
        pan_drag::fold(&mut anchor, delta, &mut v, |_| {});
        assert_eq!(v, Viewport { pan, zoom: 1.0 });
        assert_eq!(anchor, start);
    }
}

/// What the wheel does during a held pan stays: the next frame pans on from it. A drag of 100 px
/// zoomed by 1.05 about (500, 400) gives (500 − 400 · 1.05, 400 − 400 · 1.05) = (80, −20), and one
/// more px (81, −20); 40 px scrolled then stay beside the drag, (81, 20). Within 1e-4, as 1.05 is
/// not an f32. Esc takes the drag's 101 px back and keeps the rest.
#[test]
fn a_scroll_during_a_pan_stays() {
    let mut anchor = Vec2::ZERO;
    let mut v = Viewport {
        pan: Vec2::ZERO,
        zoom: 1.0,
    };
    let mut fold = |delta: f32, scroll: &dyn Fn(&mut Viewport), want: Vec2| {
        pan_drag::fold(&mut anchor, Vec2::new(delta, 0.0), &mut v, scroll);
        assert!((v.pan - want).abs().max_element() < 1e-4, "{v:?}");
    };
    let range = ZoomRange { min: 0.1, max: 5.0 };
    let zoomed = |v: &mut Viewport| range.zoom_about(v, Vec2::new(500.0, 400.0), 1.05);
    fold(100.0, &zoomed, Vec2::new(80.0, -20.0));
    fold(101.0, &|_| {}, Vec2::new(81.0, -20.0));
    fold(101.0, &|v| v.pan.y += 40.0, Vec2::new(81.0, 20.0));
    fold(101.0, &|_| {}, Vec2::new(81.0, 20.0));
    let mut camera = CameraGesture {
        held: Some(HeldDrag {
            drag: Held::Pan(anchor),
            left: v,
        }),
    };
    let back = camera.cancel(v).unwrap();
    assert!((back.pan - Vec2::new(-20.0, 20.0)).abs().max_element() < 1e-4);
    assert_eq!(back.zoom, v.zoom);
}

/// What the wheel does during a held zoom drag stays. In an 800 × 600 pane, 200 px double the zoom
/// from 1 at pan (0, 0) to 2 at (−400, −300). 40 px scrolled down put the pan at −260, and the drag
/// goes on from there: the anchor is the camera at half that zoom about the center, pan
/// 300 − (300 + 260) / 2 = 20. Esc leaves that one.
#[test]
fn a_scroll_during_a_zoom_drag_stays() {
    let pane = Vec2::new(800.0, 600.0);
    let at = |x: f32, y: f32, zoom: f32| Viewport {
        pan: Vec2::new(x, y),
        zoom,
    };
    let mut anchor = at(0.0, 0.0, 1.0);
    let travel = Vec2::new(200.0, 0.0);
    let doubled = fold_zoom(&mut anchor, travel, pane, |_| {});
    assert_eq!(doubled, at(-400.0, -300.0, 2.0));
    let scrolled = fold_zoom(&mut anchor, travel, pane, |v| v.pan.y += 40.0);
    assert_eq!(scrolled, at(-400.0, -260.0, 2.0));
    assert_eq!(anchor, at(0.0, 20.0, 1.0));
    assert_eq!(fold_zoom(&mut anchor, travel, pane, |_| {}), scrolled);

    let mut camera = CameraGesture {
        held: Some(HeldDrag {
            drag: Held::Zoom(anchor),
            left: scrolled,
        }),
    };
    assert_eq!(camera.cancel(scrolled), Some(at(0.0, 20.0, 1.0)));
    assert!(!camera.in_flight());
}

/// A camera command during a held drag stays. A pan by 100 px in a 1200 × 800 pane puts the world's
/// (500, 400) at the center; Zoom In keeps it there at √2, a still pointer leaves the camera alone,
/// and one more px of drag pans on by one. A zoom drag ends on the command.
#[test]
fn a_held_drag_goes_on_from_where_a_command_put_the_camera() {
    use std::f32::consts::SQRT_2;

    use palantir::PointerButton;
    use scenarium::GraphId;

    use crate::core::document::internals::DocumentFixture;
    use crate::gui::frame::canvas_action::CanvasAction;
    use crate::gui::frame::view_framing::{ViewFraming, ZoomStep};
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::{canvas, wid};

    let camera = |h: &CanvasHarness| h.document().main_view.viewport;
    let mut h = CanvasHarness::new(DocumentFixture::probes(1));
    h.prime(2);
    let pane = canvas::size(h.ui.ui_mut(), GraphId::Main).unwrap();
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
