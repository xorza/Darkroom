use glam::DVec2;

use crate::registration::resample::source_pos::SourcePos;
use common::USize2;

const SIZE: USize2 = USize2::new(10, 6);

/// Inside the footprint a position splits into its floor and the exact remainder; the rim is
/// inclusive, and anything past it or not finite is outside.
#[test]
fn within_splits_inside_the_footprint_only() {
    let split = |x, y| SourcePos::within(DVec2::new(x, y), SIZE);
    assert_eq!(
        split(3.25, 4.75),
        Some(SourcePos {
            cell_x: 3,
            cell_y: 4,
            fx: 0.25,
            fy: 0.75
        })
    );
    assert_eq!(
        split(-0.5, 5.5),
        Some(SourcePos {
            cell_x: -1,
            cell_y: 5,
            fx: 0.5,
            fy: 0.5
        })
    );
    for (x, y) in [
        (-0.500_000_1, 1.0),
        (9.500_000_1, 1.0),
        (1.0, 5.500_000_1),
        (f64::NAN, 1.0),
        (1.0, f64::INFINITY),
    ] {
        assert_eq!(split(x, y), None, "({x}, {y})");
    }
}

/// The fraction keeps its precision where the position would not: at x = 6000.123, f32 spacing
/// is 4.9e-4, so narrowing first loses 4.7e-5 of the fraction; the f64 split keeps 0.123 to 7.5e-9.
#[test]
fn the_fraction_is_split_before_it_is_narrowed() {
    let p = SourcePos::within(DVec2::new(6000.123, 2.0), USize2::new(8000, 4)).unwrap();
    assert_eq!(p.cell_x, 6000);
    assert!((f64::from(p.fx) - 0.123).abs() < 1e-8, "{}", p.fx);
    let narrowed_first = 6000.123f32 - 6000.0;
    assert!((f64::from(narrowed_first) - 0.123).abs() > 4e-5);
}

/// The nearest pixel, a half rounding up: on 2 × 2 pixels, (0.4, 0.4) is pixel 0, (1.4, 0.4) is 1,
/// (0.4, 1.4) is 2, and (0.5, 0) rounds up to 1. In the rim past the outer centres it holds to the
/// edge pixel: (1.45, −0.45) is 1 and (−0.25, 1) is 2, and so are the footprint's own corners.
#[test]
fn nearest_rounds_a_half_up() {
    let size = USize2::new(2, 2);
    for (x, y, expected) in [
        (0.4, 0.4, 0),
        (1.4, 0.4, 1),
        (0.4, 1.4, 2),
        (1.4, 1.4, 3),
        (0.5, 0.0, 1),
        (1.45, -0.45, 1),
        (-0.25, 1.0, 2),
        (-0.5, -0.5, 0),
        (1.5, 1.5, 3),
    ] {
        let pos = SourcePos::within(DVec2::new(x, y), size).unwrap();
        assert_eq!(pos.nearest_idx(size), expected, "({x}, {y})");
    }
}
