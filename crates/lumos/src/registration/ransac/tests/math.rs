use super::*;
use crate::registration::ransac::sampling::adaptive_iterations;

/// A sample is degenerate at a noise scale of 1 px when two of its points are under 1 px apart —
/// exactly 1 px is not — or when any three of them form a triangle less than 1 px high over its
/// longest side. The height is what the noise blurs, whatever the triangle's size: 0.5 px off a
/// 1000 px baseline is as degenerate as 0.5 px off a 10 px one, and three collinear points that
/// leave out the first are caught too.
#[test]
fn degenerate_samples() {
    let p = DVec2::new;
    for (points, degenerate, why) in [
        (&[][..], false, "empty"),
        (&[p(1.0, 2.0)][..], false, "one point"),
        (&[p(5.0, 5.0), p(5.0, 5.5)][..], true, "0.5 px apart"),
        (&[p(0.0, 0.0), p(0.99, 0.0)][..], true, "0.99 px apart"),
        (&[p(0.0, 0.0), p(1.0, 0.0)][..], false, "exactly 1 px apart"),
        (&[p(0.0, 0.0), p(10.0, 0.0)][..], false, "10 px apart"),
        (
            &[p(0.0, 0.0), p(10.0, 0.0), p(20.0, 0.0)][..],
            true,
            "collinear on x",
        ),
        (
            &[p(0.0, 0.0), p(10.0, 10.0), p(20.0, 20.0)][..],
            true,
            "collinear on y = x",
        ),
        (
            &[p(0.0, 0.0), p(10.0, 0.0), p(5.0, 0.5)][..],
            true,
            "0.5 px high over a 10 px side",
        ),
        (
            &[p(0.0, 0.0), p(1000.0, 0.0), p(500.0, 0.5)][..],
            true,
            "0.5 px high over a 1000 px side",
        ),
        (
            &[p(0.0, 0.0), p(1000.0, 0.0), p(500.0, 2.0)][..],
            false,
            "2 px high over a 1000 px side",
        ),
        (
            &[p(0.0, 0.0), p(10.0, 0.0), p(5.0, 10.0)][..],
            false,
            "a triangle 10 px high",
        ),
        (
            &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.1, 0.1)][..],
            true,
            "a quad with a point 0.14 px from another",
        ),
        (
            &[p(0.0, 0.0), p(5.0, 0.0), p(10.0, 0.0), p(15.0, 0.0)][..],
            true,
            "a collinear quad",
        ),
        (
            &[p(0.0, 50.0), p(0.0, 0.0), p(50.0, 0.0), p(100.0, 0.0)][..],
            true,
            "a quad whose last three are collinear",
        ),
        (
            &[p(0.0, 0.0), p(100.0, 0.0), p(100.0, 100.0), p(0.0, 100.0)][..],
            false,
            "a square",
        ),
    ] {
        assert_eq!(is_sample_degenerate(points, 1.0), degenerate, "{why}");
    }
}

/// `⌈ln(1 − confidence)/ln(1 − p)⌉`, `p` the chance that a sample of distinct pairs is all inliers,
/// within the cap: 1000 here, and 40 in the last row.
#[test]
fn adaptive_iterations_hand_values() {
    for (inliers, pairs, sample, confidence, cap, expected, derivation) in [
        (10, 10, 2, 0.99, 1000, 1, "every pair an inlier"),
        (9, 10, 2, 0.99, 1000, 3, "p = 72/90: ln 0.01/ln 0.2 = 2.861"),
        (
            3,
            10,
            2,
            0.99,
            1000,
            67,
            "p = 6/90: ln 0.01/ln(14/15) = 66.75",
        ),
        (
            5,
            10,
            2,
            0.999,
            1000,
            28,
            "p = 20/90: ln 0.001/ln(7/9) = 27.49",
        ),
        (
            10,
            100,
            2,
            0.999,
            1000,
            757,
            "p = 90/9900: ln 0.001/ln(109/110) = 756.4",
        ),
        (
            5,
            10,
            3,
            0.999,
            1000,
            80,
            "p = 60/720: ln 0.001/ln(11/12) = 79.39",
        ),
        (
            5,
            10,
            4,
            0.995,
            1000,
            220,
            "p = 120/5040: ln 0.005/ln(41/42) = 219.87",
        ),
        (1, 10, 2, 0.99, 1000, 1000, "fewer inliers than a sample"),
        (10, 100, 2, 0.999, 40, 40, "757 capped"),
    ] {
        assert_eq!(
            adaptive_iterations(inliers, pairs, sample, confidence, cap),
            expected,
            "{derivation}"
        );
    }
}
