//! Tests for 3x3 median filter.

use common::Buffer2;

use crate::star_detection::median_filter::test_internals::apply_3x3;
use crate::star_detection::median_filter::*;
use common::Rng;
use glam::USizeVec2;

#[test]
fn small_image_2x2() {
    let pixels = Buffer2::new((2, 2), vec![0.1, 0.2, 0.3, 0.4]);
    let mut output = Buffer2::new_default((2, 2));
    apply_3x3(&pixels, &mut output);

    // Image too small for 3×3 filter, should return exact copy
    assert_eq!(output[(0, 0)], 0.1);
    assert_eq!(output[(1, 0)], 0.2);
    assert_eq!(output[(0, 1)], 0.3);
    assert_eq!(output[(1, 1)], 0.4);
}

#[test]
fn small_image_1x1() {
    let pixels = Buffer2::new((1, 1), vec![0.5]);
    let mut output = Buffer2::new_default((1, 1));
    apply_3x3(&pixels, &mut output);

    assert_eq!(output.len(), 1);
    assert!((output[0] - 0.5).abs() < 1e-6);
}

/// Every order of six distinct values — 720 of them — and every pattern of two values: the
/// network must sort all, not just the orders a hand-picked case happens to take.
#[test]
fn median_networks_sort_every_order() {
    fn orders(n: usize) -> Vec<Vec<f32>> {
        let mut all: Vec<Vec<f32>> = vec![Vec::new()];
        for _ in 0..n {
            let mut longer = Vec::new();
            for prefix in &all {
                for v in (0..n).map(|v| v as f32).filter(|v| !prefix.contains(v)) {
                    let mut next = prefix.clone();
                    next.push(v);
                    longer.push(next);
                }
            }
            all = longer;
        }
        all
    }
    for order in orders(6) {
        assert_eq!(median6(&mut order.clone()), 2.5, "{order:?}");
    }
    for order in orders(4) {
        assert_eq!(median4(&mut order.clone()), 1.5, "{order:?}");
    }
    for bits in 0..64u32 {
        let mut v: Vec<f32> = (0..6).map(|i| ((bits >> i) & 1) as f32).collect();
        let mut sorted = v.clone();
        sorted.sort_by(f32::total_cmp);
        assert_eq!(
            median6(&mut v),
            f32::midpoint(sorted[2], sorted[3]),
            "{bits:06b}"
        );
    }
}

#[test]
fn median_at_edge_truth_table() {
    #[derive(Debug)]
    struct EdgeMedianCase {
        pos: USizeVec2,
        expected: f32,
    }

    #[rustfmt::skip]
    let pixels = vec![
        0.1, 0.2, 0.3, 0.4,
        0.5, 0.6, 0.7, 0.8,
        0.9, 1.0, 1.1, 1.2,
        1.3, 1.4, 1.5, 1.6,
    ];
    let cases = [
        EdgeMedianCase {
            pos: USizeVec2::new(0, 0),
            expected: 0.35,
        },
        EdgeMedianCase {
            pos: USizeVec2::new(3, 0),
            expected: 0.55,
        },
        EdgeMedianCase {
            pos: USizeVec2::new(0, 3),
            expected: 1.15,
        },
        EdgeMedianCase {
            pos: USizeVec2::new(3, 3),
            expected: 1.35,
        },
        EdgeMedianCase {
            pos: USizeVec2::new(1, 0),
            expected: 0.4,
        },
        EdgeMedianCase {
            pos: USizeVec2::new(1, 3),
            expected: 1.2,
        },
    ];

    for case in cases {
        let plane = Buffer2::new((4, 4), pixels.clone());
        let actual = MedianRows::of(&plane, case.pos.y).median_at_edge(case.pos.x);
        assert!((actual - case.expected).abs() < 1e-6, "{case:?}");
    }
}

/// The median of the in-frame 3×3 neighbourhood by sorting it: 9 values inside, 6 on an edge, 4
/// at a corner, the two middle ones averaged when even.
fn reference_median(pixels: &Buffer2<f32>, x: usize, y: usize) -> f32 {
    let mut values: Vec<f32> = (y.saturating_sub(1)..(y + 2).min(pixels.height()))
        .flat_map(|ny| (x.saturating_sub(1)..(x + 2).min(pixels.width())).map(move |nx| (nx, ny)))
        .map(|(nx, ny)| pixels[(nx, ny)])
        .collect();
    values.sort_by(f32::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        f32::midpoint(values[mid - 1], values[mid])
    }
}

/// Every pixel equals the sorted reference, bit for bit, on random fields whose rows all differ —
/// so a row read from the wrong offset, at a SIMD remainder or where the parallel split cuts the
/// rows, changes the answer. The sizes cover the 3×3 minimum, odd widths past every lane count,
/// one-row-thick interiors both ways, and frames tall enough to split across threads.
#[test]
fn matches_a_sorted_reference_everywhere() {
    for (width, height) in [
        (3, 3),
        (4, 4),
        (5, 7),
        (17, 9),
        (33, 3),
        (3, 33),
        (100, 4),
        (4, 100),
        (130, 67),
        (1031, 37),
    ] {
        let mut rng = Rng::seeded((width * 1000 + height) as u64);
        let pixels = Buffer2::from_fn((width, height), |_| rng.unit_f32());
        let mut output = Buffer2::new_default((width, height));
        apply_3x3(&pixels, &mut output);
        for y in 0..height {
            for x in 0..width {
                assert_eq!(
                    output[(x, y)],
                    reference_median(&pixels, x, y),
                    "{width}×{height} at ({x}, {y})"
                );
            }
        }
    }
}
