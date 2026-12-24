use super::*;
use crate::gui::pane::graph_ui::scene::wire::Wire;

#[test]
fn region_inverts_the_canvas_transform() {
    // outer = pan + zoom * world, so world = (outer - pan) / zoom.
    // Screen 800x600 at pan (100, 50), zoom 2: world min =
    // ((0,0) - (100,50)) / 2 = (-50,-25), size = (800,600)/2 =
    // (400,300).
    let vp = Viewport {
        pan: Vec2::new(100.0, 50.0),
        zoom: 2.0,
    };
    let region = CullRegion::new(Some(Size::new(800.0, 600.0)), &vp, 0.0);
    let r = region.visible.unwrap();
    assert_eq!(r.min, Vec2::new(-50.0, -25.0));
    assert_eq!(r.size, Size::new(400.0, 300.0));

    // Different pan/zoom gives a different world rect: zoom 0.5 shows 4x the area, from the
    // world's origin.
    let vp = Viewport {
        pan: Vec2::ZERO,
        zoom: 0.5,
    };
    let r2 = CullRegion::new(Some(Size::new(800.0, 600.0)), &vp, 0.0)
        .visible
        .unwrap();
    assert_eq!(r2.min, Vec2::ZERO);
    assert_eq!(r2.size, Size::new(1600.0, 1200.0));
    assert_ne!(r.size, r2.size);

    let unmeasured = CullRegion::new(None, &vp, 0.0);
    assert_eq!(unmeasured.visible, None);
}

#[test]
fn node_cull_cases() {
    let region = CullRegion {
        visible: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        node_margin: 33.0,
    };
    let body = |x: f32, y: f32| Some(Rect::new(x, y, 10.0, 10.0));
    // Inside, straddling the edge, fully outside.
    assert!(region.keeps_node(body(50.0, 50.0)));
    assert!(region.keeps_node(body(-5.0, 95.0)));
    assert!(!region.keeps_node(body(200.0, 0.0)));
    assert!(!region.keeps_node(body(0.0, -50.0)));
    // Unmeasured node or unmeasured canvas: always record.
    assert!(region.keeps_node(None));
    assert!(!region.keeps_node(body(9999.0, 9999.0)));
    let unmeasured = CullRegion {
        visible: None,
        ..region
    };
    assert!(unmeasured.keeps_node(body(9999.0, 9999.0)));
    // A body ending 33 above the view still paints into it, and one 34 above does not.
    assert!(region.keeps_node(body(50.0, -43.0)));
    assert!(!region.keeps_node(body(50.0, -44.0)));
}

#[test]
fn wire_cull_uses_the_control_hull() {
    let region = CullRegion {
        visible: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        node_margin: 33.0,
    };
    // Level wire: zero-height hull box, handles between the ends.
    let level = |x0: f32, x1: f32, y: f32| Wire {
        p0: Vec2::new(x0, y),
        p1: Vec2::new(x0 + 10.0, y),
        p2: Vec2::new(x1 - 10.0, y),
        p3: Vec2::new(x1, y),
    };
    let flat = |x0: f32, x1: f32| level(x0, x1, 50.0);

    // Both endpoints off-screen left/right, hull crosses the view.
    assert!(region.keeps_rect(flat(-50.0, 150.0).hull()));
    // A hull of no height is kept a stroke's margin from the view, and dropped a pixel past it.
    assert!(region.keeps_rect(level(-50.0, 150.0, -16.0).hull()));
    assert!(!region.keeps_rect(level(-50.0, 150.0, -17.0).hull()));
    // Entirely right of the view.
    assert!(!region.keeps_rect(flat(200.0, 300.0).hull()));
    // Endpoints outside the view, but a handle drags the hull in: the curve can bow into the
    // viewport.
    let bowed = Wire {
        p0: Vec2::new(150.0, -50.0),
        p1: Vec2::new(50.0, -50.0),
        p2: Vec2::new(50.0, 150.0),
        p3: Vec2::new(150.0, 150.0),
    };
    assert!(region.keeps_rect(bowed.hull()));
    // No viewport → no culling.
    let unmeasured = CullRegion {
        visible: None,
        ..region
    };
    assert!(unmeasured.keeps_rect(flat(200.0, 300.0).hull()));
}
