use glam::Vec2;

use crate::core::document::viewport::Viewport;
use crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::CameraGesture;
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
    assert!(camera.cancel_pan(now).is_none(), "nothing to cancel");

    let start = Vec2::new(100.0, 40.0);
    camera.pan = Some(start);
    assert_eq!(
        camera.cancel_pan(now),
        Some(Viewport {
            pan: start,
            zoom: 2.0
        })
    );
    assert!(camera.pan.is_none(), "the pan is over");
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
    let mut camera = CameraGesture {
        pan: Some(Vec2::ZERO),
    };
    let mut v = Viewport {
        pan: Vec2::ZERO,
        zoom: 1.0,
    };
    let mut fold = |delta: f32, scroll: &dyn Fn(&mut Viewport), want: Vec2| {
        let anchor = camera.pan.as_mut().expect("the pan is held");
        pan_drag::fold(anchor, Vec2::new(delta, 0.0), &mut v, scroll);
        assert!((v.pan - want).abs().max_element() < 1e-4, "{v:?}");
    };
    let range = ZoomRange { min: 0.1, max: 5.0 };
    let zoomed = |v: &mut Viewport| range.zoom_about(v, Vec2::new(500.0, 400.0), 1.05);
    fold(100.0, &zoomed, Vec2::new(80.0, -20.0));
    fold(101.0, &|_| {}, Vec2::new(81.0, -20.0));
    fold(101.0, &|v| v.pan.y += 40.0, Vec2::new(81.0, 20.0));
    fold(101.0, &|_| {}, Vec2::new(81.0, 20.0));
    let back = camera.cancel_pan(v).unwrap();
    assert!((back.pan - Vec2::new(-20.0, 20.0)).abs().max_element() < 1e-4);
    assert_eq!(back.zoom, v.zoom);
}
