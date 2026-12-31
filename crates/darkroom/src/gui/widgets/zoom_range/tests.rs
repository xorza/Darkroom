use glam::UVec2;
use palantir::{Harness, ScrollDelta, WheelDelta};

use super::*;

/// The canvas's range; any range does, and this one has room on both sides of 1:1.
const RANGE: ZoomRange = ZoomRange { min: 0.1, max: 5.0 };

/// The world point under the pivot stays under it, also when the zoom clamps
/// and the factor that applies is not the one asked for. A zoom outside the
/// range steps back toward it and never away.
#[test]
fn zoom_about_holds_the_pivot_and_clamps() {
    #[derive(Debug)]
    struct Case {
        pan: Vec2,
        zoom: f32,
        pivot: Vec2,
        factor: f32,
        expected_zoom: f32,
    }
    let cases = [
        Case {
            pan: Vec2::new(40.0, 20.0),
            zoom: 1.5,
            pivot: Vec2::new(200.0, 150.0),
            factor: 1.3,
            expected_zoom: 1.5 * 1.3,
        },
        Case {
            pan: Vec2::new(-15.0, 75.0),
            zoom: 0.8,
            pivot: Vec2::new(300.0, 200.0),
            factor: 1.1,
            expected_zoom: 0.8 * 1.1,
        },
        Case {
            pan: Vec2::new(10.0, 10.0),
            zoom: RANGE.max * 0.9,
            pivot: Vec2::new(100.0, 100.0),
            factor: 5.0,
            expected_zoom: RANGE.max,
        },
        Case {
            pan: Vec2::new(10.0, 10.0),
            zoom: RANGE.min * 1.1,
            pivot: Vec2::new(100.0, 100.0),
            factor: 0.01,
            expected_zoom: RANGE.min,
        },
        // Above the range, as a fit to a tiny image is: a step in holds, a step out moves.
        Case {
            pan: Vec2::new(10.0, 10.0),
            zoom: 8.0,
            pivot: Vec2::new(100.0, 100.0),
            factor: 1.25,
            expected_zoom: 8.0,
        },
        Case {
            pan: Vec2::new(10.0, 10.0),
            zoom: 8.0,
            pivot: Vec2::new(100.0, 100.0),
            factor: 0.5,
            expected_zoom: 4.0,
        },
        // Below it, as a fit to a huge image is: a step out holds, a step in moves.
        Case {
            pan: Vec2::new(10.0, 10.0),
            zoom: 0.05,
            pivot: Vec2::new(100.0, 100.0),
            factor: 0.5,
            expected_zoom: 0.05,
        },
        Case {
            pan: Vec2::new(10.0, 10.0),
            zoom: 0.05,
            pivot: Vec2::new(100.0, 100.0),
            factor: 1.5,
            expected_zoom: 0.075,
        },
    ];
    for Case {
        pan,
        zoom,
        pivot,
        factor,
        expected_zoom,
    } in cases
    {
        let world_before = (pivot - pan) / zoom;
        let mut v = Viewport { pan, zoom };
        RANGE.zoom_about(&mut v, pivot, factor);
        let Viewport { pan, zoom } = v;
        assert_eq!(zoom, expected_zoom, "factor {factor}");
        // Four f32 roundings lie between the two world points: the effective
        // factor, the scaled offset, and the two subtractions.
        let drift = ((pivot - pan) / zoom - world_before).abs().max_element();
        let tolerance = 4.0 * f32::EPSILON * world_before.abs().max_element();
        assert!(
            drift <= tolerance,
            "factor {factor}: the world point under the pivot drifted by {drift}",
        );
    }
}

#[test]
fn zoom_about_ignores_non_positive_or_non_finite_factor() {
    // Defensive: pathological factors leave the viewport unchanged.
    let pan0 = Vec2::new(5.0, 7.0);
    let zoom0 = 1.25;
    for bad in [0.0_f32, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut v = Viewport {
            pan: pan0,
            zoom: zoom0,
        };
        RANGE.zoom_about(&mut v, Vec2::new(50.0, 50.0), bad);
        let Viewport { pan, zoom } = v;
        assert_eq!(pan, pan0, "pan moved on bad factor {bad}");
        assert_eq!(zoom, zoom0, "zoom moved on bad factor {bad}");
    }
}

/// A wheel's vertical notches zoom, 1.05 each and up in, whatever lines or pages the system's
/// setting makes of them; a touchpad's pixels pan both ways, and a sideways turn, as Shift makes of
/// a wheel, pans by its lines or by a page, max(0.875 × 70, 70 − 40) = 61.25 px. The command key
/// zooms by both devices' vertical travel, a line of pixels as a notch. A pinch zooms under either.
#[test]
fn a_scroll_frame_goes_by_the_device_and_the_command_key() {
    let h = Harness::new(UVec2::new(100, 100));
    let line_px = h.window().theme().text.line_height();
    let pixels = WheelDelta::pixels(Vec2::new(3.0, -line_px));
    let notch = WheelDelta::notches(Vec2::new(0.0, -1.0));
    let three_lines = WheelDelta {
        lines: Vec2::new(0.0, -3.0),
        ..notch
    };
    let page = WheelDelta {
        lines: Vec2::ZERO,
        pages: Vec2::new(0.0, -1.0),
        ..notch
    };
    let sideways = WheelDelta::notches(Vec2::new(2.0, 0.0));
    let sideways_page = WheelDelta {
        lines: Vec2::ZERO,
        pages: Vec2::new(1.0, 0.0),
        ..sideways
    };
    let swipe = Vec2::new(3.0, -line_px);
    let still = Vec2::ZERO;
    let none = Modifiers::NONE;
    let shift = Modifiers::SHIFT;
    let ctrl = Modifiers::CTRL;
    for (wheel, pinch, mods, scrolled, zoom) in [
        (notch, 1.0, none, still, 1.05),
        (three_lines, 1.0, none, still, 1.05),
        (page, 1.0, none, still, 1.05),
        (pixels, 1.0, none, swipe, 1.0),
        (notch + pixels, 1.0, none, swipe, 1.05),
        (sideways, 1.0, shift, Vec2::new(2.0 * line_px, 0.0), 1.0),
        (sideways_page, 1.0, shift, Vec2::new(61.25, 0.0), 1.0),
        (notch, 1.0, ctrl, still, 1.05),
        (three_lines, 1.0, ctrl, still, 1.05),
        (pixels, 1.0, ctrl, still, 1.05),
        (sideways, 1.0, ctrl, still, 1.0),
        (WheelDelta::ZERO, 1.5, none, still, 1.5),
        (WheelDelta::ZERO, 1.5, ctrl, still, 1.5),
    ] {
        let scroll = ScrollInput {
            delta: ScrollDelta {
                wheel,
                zoom: ZoomFactor::new(pinch).unwrap(),
            },
            at: Vec2::new(30.0, 40.0),
            local: Vec2::new(3.0, 4.0),
            mods,
        };
        assert_eq!(
            ScrollFrame::new(h.window(), scroll, Size::new(70.0, 80.0)),
            ScrollFrame {
                pivot: Vec2::new(3.0, 4.0),
                scrolled,
                zoom: ZoomFactor::new(zoom).unwrap(),
            },
            "{wheel:?}, pinch {pinch}, {mods:?}",
        );
    }
}

/// A frame pans against its travel, then zooms about its pivot. From pan (10, 20) at 2×, a scroll of
/// (3, 4) pans to (7, 16); doubling about (100, 50) then puts it at 100 − 93 × 2 = −86 and
/// 50 − 34 × 2 = −18.
#[test]
fn a_fold_pans_then_zooms_about_the_pivot() {
    let folded = |zoom: f32| {
        let mut v = Viewport {
            pan: Vec2::new(10.0, 20.0),
            zoom: 2.0,
        };
        RANGE.fold_scroll(
            &mut v,
            ScrollFrame {
                pivot: Vec2::new(100.0, 50.0),
                scrolled: Vec2::new(3.0, 4.0),
                zoom: ZoomFactor::new(zoom).unwrap(),
            },
        );
        v
    };
    for (zoom, pan, to) in [
        (1.0, Vec2::new(7.0, 16.0), 2.0),
        (2.0, Vec2::new(-86.0, -18.0), 4.0),
    ] {
        assert_eq!(folded(zoom), Viewport { pan, zoom: to }, "zoom {zoom}");
    }
}
