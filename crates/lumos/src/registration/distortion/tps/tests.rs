use std::f64::consts::{E, LN_2};

use crate::registration::distortion::tps::*;

fn square_source_5() -> Vec<DVec2> {
    vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(0.0, 100.0),
        DVec2::new(100.0, 100.0),
        DVec2::new(50.0, 50.0),
    ]
}

pub(super) fn square_source_4() -> Vec<DVec2> {
    vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(0.0, 100.0),
        DVec2::new(100.0, 100.0),
    ]
}

/// How far a fit may miss what it reproduces exactly: its control points, and anywhere for an
/// affine map, which a thin-plate spline holds in its affine part with no bending. The solve on a
/// few dozen points with coordinates up to 1000 px rounds to ~1e-13 px; 1e-9 holds it.
pub(super) const EXACT_PX: f64 = 1e-9;

/// The spline over [`square_source_5`] in closed form. In its normalized coordinates the points are
/// the corners (±1, ±1) and the centre, and of weights on them only `q₁` = (1, 1, 1, 1, −4) and
/// `q₂` = (1, −1, −1, 1, 0) are orthogonal to 1, x and y. With `U(2) = 4 ln 2`, `U(√2) = ln 2` and
/// `U(2√2) = 12 ln 2`, `q₁ᵀKq₁ = 48 ln 2`, `q₂ᵀKq₂ = 16 ln 2` and `q₁ᵀKq₂ = 0`, so an
/// axis's targets `v` weigh `α·q₁ + β·q₂` with `α = q₁·v/(48 ln 2 + 20λ)` and
/// `β = q₂·v/(16 ln 2 + 4λ)`.
#[derive(Debug)]
struct SquareSpline {
    alpha: DVec2,
    beta: DVec2,
    regularization: f64,
}

impl SquareSpline {
    const Q1: [f64; 5] = [1.0, 1.0, 1.0, 1.0, -4.0];
    const Q2: [f64; 5] = [1.0, -1.0, -1.0, 1.0, 0.0];
    /// The pixels of a normalized unit: half the square's side.
    const SCALE: f64 = 50.0;

    fn new(target: &[DVec2; 5], regularization: f64) -> Self {
        let onto = |q: [f64; 5]| -> DVec2 {
            q.iter()
                .zip(target)
                .map(|(&q, &t)| q * t / Self::SCALE)
                .sum()
        };
        Self {
            alpha: onto(Self::Q1) / (48.0 * LN_2 + 20.0 * regularization),
            beta: onto(Self::Q2) / (16.0 * LN_2 + 4.0 * regularization),
            regularization,
        }
    }

    fn energy(&self) -> f64 {
        48.0 * LN_2 * self.alpha.length_squared() + 16.0 * LN_2 * self.beta.length_squared()
    }

    /// `λ` times each point's weight, in pixels.
    fn residuals(&self) -> [f64; 5] {
        std::array::from_fn(|i| {
            let weight = self.alpha * Self::Q1[i] + self.beta * Self::Q2[i];
            self.regularization * weight.length() * Self::SCALE
        })
    }
}

#[track_caller]
fn assert_relative(got: f64, expected: f64) {
    assert!(
        (got - expected).abs() <= 1e-9 * expected.abs(),
        "{got:e} vs {expected:e}"
    );
}

#[track_caller]
pub(super) fn assert_near(got: DVec2, expected: DVec2, tol: f64) {
    assert!(
        got.abs_diff_eq(expected, tol),
        "{got} vs {expected}, beyond {tol}"
    );
}

pub(super) fn fit_default(source: &[DVec2], target: &[DVec2]) -> ThinPlateSpline {
    ThinPlateSpline::fit(
        source,
        target,
        TpsConfig {
            regularization: 0.0,
        },
    )
    .unwrap()
}

fn assert_control_points_exact(tps: &ThinPlateSpline, source: &[DVec2], target: &[DVec2]) {
    for (i, (&src, &tgt)) in source.iter().zip(target.iter()).enumerate() {
        let t = tps.transform(src);
        assert!(
            t.abs_diff_eq(tgt, EXACT_PX),
            "control point {i}: {t} vs {tgt}"
        );
    }
}

#[test]
fn tps_kernel_known_values() {
    // U(0) = 0 by convention (limit as r -> 0)
    assert_eq!(tps_kernel(0.0), 0.0);

    assert_eq!(tps_kernel(1e-15), 0.0);
    assert_eq!(tps_kernel(1e-11), 0.0);

    // At the threshold boundary: 1e-10 should return ~0 (may have tiny FP noise)
    assert!(tps_kernel(1e-10).abs() < 1e-15);

    assert!((tps_kernel(1.0)).abs() < 1e-15);

    // U(e) = e^2 * ln(e) = e^2 * 1 = e^2 = 7.389056098...
    let e = E;
    let expected = e * e; // 7.38905609893065
    assert!((tps_kernel(e) - expected).abs() < 1e-12);

    // U(2) = 2^2 * ln(2) = 4 * 0.693147... = 2.772588...
    let expected_2 = 4.0 * 2.0_f64.libm_ln(); // 2.772588722239781
    assert!((tps_kernel(2.0) - expected_2).abs() < 1e-12);

    // U(0.5) = 0.25 * ln(0.5) = 0.25 * (-0.693147...) = -0.173286...
    // Note: U is negative for r < 1 because ln(r) < 0
    let expected_half = 0.25 * 0.5_f64.libm_ln(); // -0.17328679513998632
    assert!((tps_kernel(0.5) - expected_half).abs() < 1e-12);

    // U(10) = 100 * ln(10) = 100 * 2.302585... = 230.2585...
    let expected_10 = 100.0 * 10.0_f64.libm_ln(); // 230.25850929940458
    assert!((tps_kernel(10.0) - expected_10).abs() < 1e-10);
}

#[test]
fn compute_normalization_square() {
    let points = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(0.0, 100.0),
        DVec2::new(100.0, 100.0),
    ];
    let norm = compute_normalization(&points);
    // center = (50, 50), scale = max(100, 100) / 2 = 50
    assert_eq!(norm, PointNormalization::new(DVec2::new(50.0, 50.0), 50.0));

    // The box corner normalizes to the unit corner: (100 - 50) / 50 = 1.
    let corner = DVec2::new(100.0, 100.0);
    assert_near(norm.normalize(corner), DVec2::ONE, 1e-12);
    assert_near(norm.denormalize(DVec2::ONE), corner, 1e-12);
    // A displacement carries no center, only the scale.
    let delta = DVec2::new(25.0, -50.0);
    assert_near(norm.normalize_delta(delta), DVec2::new(0.5, -1.0), 1e-12);
    assert_near(norm.denormalize_delta(DVec2::new(0.5, -1.0)), delta, 1e-12);
}

#[test]
fn compute_normalization_rectangle() {
    let points = vec![
        DVec2::new(10.0, 20.0),
        DVec2::new(210.0, 20.0),
        DVec2::new(10.0, 80.0),
        DVec2::new(210.0, 80.0),
    ];
    let norm = compute_normalization(&points);
    // Bounding box: [10,210] x [20,80]
    // center = ((10+210)/2, (20+80)/2) = (110, 50)
    // range = (200, 60), max = 200, scale = 100
    assert_eq!(
        norm,
        PointNormalization::new(DVec2::new(110.0, 50.0), 100.0)
    );

    // The short axis stays inside [-1, 1]: (20 - 50) / 100 = -0.3.
    assert_near(
        norm.normalize(DVec2::new(10.0, 20.0)),
        DVec2::new(-1.0, -0.3),
        1e-12,
    );
}

#[test]
fn compute_normalization_coincident() {
    let points = vec![
        DVec2::new(42.0, 17.0),
        DVec2::new(42.0, 17.0),
        DVec2::new(42.0, 17.0),
    ];
    let norm = compute_normalization(&points);
    assert_eq!(norm, PointNormalization::new(DVec2::new(42.0, 17.0), 1.0));
    // With scale 1 the mapping is a pure translation, so the points land on the origin.
    assert_near(norm.normalize(points[0]), DVec2::ZERO, 1e-12);
}

#[test]
fn tps_fit_empty() {
    assert!(
        ThinPlateSpline::fit(
            &[],
            &[],
            TpsConfig {
                regularization: 0.0
            }
        )
        .is_none()
    );
}

#[test]
fn tps_fit_one_point() {
    let s = vec![DVec2::new(5.0, 5.0)];
    let t = vec![DVec2::new(6.0, 6.0)];
    assert!(
        ThinPlateSpline::fit(
            &s,
            &t,
            TpsConfig {
                regularization: 0.0
            }
        )
        .is_none()
    );
}

#[test]
fn tps_fit_two_points() {
    let s = vec![DVec2::new(0.0, 0.0), DVec2::new(100.0, 100.0)];
    let t = vec![DVec2::new(1.0, 1.0), DVec2::new(101.0, 101.0)];
    assert!(
        ThinPlateSpline::fit(
            &s,
            &t,
            TpsConfig {
                regularization: 0.0
            }
        )
        .is_none()
    );
}

/// Source and target pair by index, so mismatched counts are a caller's error.
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "control points pair by index")]
fn tps_fit_mismatched_counts() {
    let source = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(0.0, 100.0),
    ];
    let target = vec![DVec2::new(1.0, 1.0), DVec2::new(101.0, 1.0)];
    let _ = ThinPlateSpline::fit(
        &source,
        &target,
        TpsConfig {
            regularization: 0.0,
        },
    );
}

/// Collinear points produce a singular TPS matrix and return None.
#[test]
fn tps_fit_collinear_returns_none() {
    // On the x-axis every y_i is 0, so P has rank 2 and the system is singular.
    let source = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(50.0, 0.0),
        DVec2::new(100.0, 0.0),
    ];
    let target = vec![
        DVec2::new(1.0, 0.0),
        DVec2::new(51.0, 0.0),
        DVec2::new(101.0, 0.0),
    ];
    let result = ThinPlateSpline::fit(
        &source,
        &target,
        TpsConfig {
            regularization: 0.0,
        },
    );
    assert!(
        result.is_none(),
        "Collinear points should produce singular matrix"
    );
}

#[test]
fn tps_exact_interpolation() {
    let source = square_source_5();
    let target = vec![
        DVec2::new(5.0, 3.0),
        DVec2::new(102.0, 1.0),
        DVec2::new(2.0, 98.0),
        DVec2::new(105.0, 103.0),
        DVec2::new(52.0, 51.0),
    ];

    let tps = fit_default(&source, &target);
    assert_control_points_exact(&tps, &source, &target);
    let residuals = tps.compute_residuals(&target);
    assert_eq!(residuals.len(), 5);
    assert!(residuals.iter().all(|&r| r <= EXACT_PX), "{residuals:?}");
}

#[test]
fn tps_three_points_exact() {
    let source = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(50.0, 100.0),
    ];
    let target: Vec<DVec2> = source.iter().map(|&p| p + DVec2::new(3.0, 7.0)).collect();

    let tps = fit_default(&source, &target);
    assert_control_points_exact(&tps, &source, &target);
    assert_eq!(tps.control_point_count(), 3);
}

#[test]
fn tps_identity() {
    let points = square_source_5();
    let tps = fit_default(&points, &points);

    assert_control_points_exact(&tps, &points, &points);

    let t = tps.transform(DVec2::new(25.0, 75.0));
    assert_near(t, DVec2::new(25.0, 75.0), EXACT_PX);

    assert!(
        tps.bending_energy().abs() < 1e-10,
        "Identity bending energy should be ~0"
    );
}

#[test]
fn tps_translation() {
    let source = square_source_4();
    let shift = DVec2::new(10.0, 5.0);
    let target: Vec<DVec2> = source.iter().map(|&p| p + shift).collect();

    let tps = fit_default(&source, &target);

    assert_control_points_exact(&tps, &source, &target);

    // Interior: (50,50) -> (60,55). Translation is affine, so TPS reproduces exactly.
    let t = tps.transform(DVec2::new(50.0, 50.0));
    assert_near(t, DVec2::new(60.0, 55.0), EXACT_PX);

    assert!(
        tps.bending_energy().abs() < 1e-6,
        "Translation bending energy: {}",
        tps.bending_energy()
    );
}

#[test]
fn tps_scaling() {
    let source = square_source_4();
    let target: Vec<DVec2> = source.iter().map(|&p| p * 1.1).collect();

    let tps = fit_default(&source, &target);

    assert_control_points_exact(&tps, &source, &target);

    // Interior: (50,50)*1.1 = (55,55)
    let t = tps.transform(DVec2::new(50.0, 50.0));
    assert_near(t, DVec2::new(55.0, 55.0), EXACT_PX);

    assert!(
        tps.bending_energy().abs() < 1e-6,
        "Scaling bending energy: {}",
        tps.bending_energy()
    );
}

#[test]
fn tps_rotation() {
    let source = square_source_4();
    let angle = 10.0_f64.to_radians();
    let cos_a = angle.libm_cos();
    let sin_a = angle.libm_sin();

    let target: Vec<DVec2> = source
        .iter()
        .map(|&p| DVec2::new(p.x * cos_a - p.y * sin_a, p.x * sin_a + p.y * cos_a))
        .collect();

    let tps = fit_default(&source, &target);
    assert_control_points_exact(&tps, &source, &target);

    // Interior: rotate (50, 50) by 10 degrees
    // cos(10deg) = 0.98481, sin(10deg) = 0.17365
    // x' = 50*0.98481 - 50*0.17365 = 50*(0.98481 - 0.17365) = 50*0.81116 = 40.558
    // y' = 50*0.17365 + 50*0.98481 = 50*(0.17365 + 0.98481) = 50*1.15846 = 57.923
    let expected = DVec2::new(50.0 * cos_a - 50.0 * sin_a, 50.0 * sin_a + 50.0 * cos_a);
    let t = tps.transform(DVec2::new(50.0, 50.0));
    assert_near(t, expected, EXACT_PX);
}

#[test]
fn tps_barrel_distortion() {
    let mut source = Vec::new();
    let mut target = Vec::new();
    let center = DVec2::new(500.0, 500.0);
    let k = 0.000_001; // barrel coefficient

    for y in (0..=1000).step_by(100) {
        for x in (0..=1000).step_by(100) {
            let s = DVec2::new(f64::from(x), f64::from(y));
            source.push(s);
            // r' = r(1 + k*r^2)
            let d = s - center;
            let r2 = d.length_squared();
            let t = center + d * (1.0 + k * r2);
            target.push(t);
        }
    }

    let tps = fit_default(&source, &target);

    let residuals = tps.compute_residuals(&target);
    let max_residual = residuals.iter().copied().fold(0.0f64, f64::max);
    assert!(max_residual <= EXACT_PX, "Max residual: {max_residual}");

    // Specific control point (400, 600):
    // d = (-100, 100), r^2 = 20000, factor = 1.02
    // expected = (500,500) + (-100,100)*1.02 = (398, 602)
    let test_s = DVec2::new(400.0, 600.0);
    let d = test_s - center;
    let r2 = d.length_squared(); // (-100)^2 + 100^2 = 20000
    let expected = center + d * (1.0 + k * r2);
    // expected = (500 + (-100)*1.02, 500 + 100*1.02) = (398.0, 602.0)
    assert!((expected.x - 398.0).abs() < 1e-6, "hand-check x");
    assert!((expected.y - 602.0).abs() < 1e-6, "hand-check y");
    let t = tps.transform(test_s);
    assert_near(t, expected, EXACT_PX);

    // Interior point (450, 550) -- between grid nodes at 100px spacing.
    // d = (-50, 50), r^2 = 5000, factor = 1.005
    // expected = (500 + (-50)*1.005, 500 + 50*1.005) = (449.75, 550.25)
    let test_mid = DVec2::new(450.0, 550.0);
    let d_mid = test_mid - center;
    let r2_mid = d_mid.length_squared(); // 2500+2500 = 5000
    let expected_mid = center + d_mid * (1.0 + k * r2_mid);
    assert!((expected_mid.x - 449.75).abs() < 1e-6, "hand-check mid x");
    assert!((expected_mid.y - 550.25).abs() < 1e-6, "hand-check mid y");
    // Between control points the spline interpolates a cubic it cannot hold: it measures 2.5e-3 px
    // off at this cell centre, and 5e-3 holds that.
    let t_mid = tps.transform(test_mid);
    assert_near(t_mid, expected_mid, 5e-3);
}

#[test]
fn tps_large_deformation() {
    let source = square_source_5();
    let target = [
        DVec2::new(0.0, 0.0),
        DVec2::new(120.0, 20.0),
        DVec2::new(20.0, 120.0),
        DVec2::new(100.0, 100.0),
        DVec2::new(60.0, 40.0),
    ];

    let tps = fit_default(&source, &target);
    assert_control_points_exact(&tps, &source, &target);

    assert_relative(tps.bending_energy(), 0.192_359_338_785_195);
    assert_relative(
        tps.bending_energy(),
        SquareSpline::new(&target, 0.0).energy(),
    );
}

/// A regularized spline trades its residuals for a lower bending energy, both by the closed form.
/// The first field at λ = 100 bends by 1.86e-6 against 3.17e-3 and misses its points by 1.7 to
/// 2.2 px.
#[test]
fn tps_regularization_follows_the_closed_form() {
    let source = square_source_5();
    for target in [
        [
            (2.0, 1.0),
            (98.0, 3.0),
            (1.0, 102.0),
            (103.0, 99.0),
            (51.0, 49.0),
        ],
        [
            (3.0, -2.0),
            (97.0, 4.0),
            (-1.0, 103.0),
            (104.0, 98.0),
            (48.0, 52.0),
        ],
    ] {
        let target = target.map(|(x, y)| DVec2::new(x, y));
        for regularization in [0.0, 1.0, 10.0, 100.0, 1000.0] {
            let tps = ThinPlateSpline::fit(&source, &target, TpsConfig { regularization }).unwrap();
            let expected = SquareSpline::new(&target, regularization);
            assert_relative(tps.bending_energy(), expected.energy());
            for (got, expected) in tps
                .compute_residuals(&target)
                .iter()
                .zip(expected.residuals())
            {
                assert!(
                    (got - expected).abs() <= EXACT_PX,
                    "λ = {regularization}: {got} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn tps_bending_energy_affine_vs_nonaffine() {
    let source = square_source_4();

    let tps_id = fit_default(&source, &source);
    assert!(
        tps_id.bending_energy().abs() < 1e-10,
        "Identity energy: {}",
        tps_id.bending_energy()
    );

    let target_trans: Vec<DVec2> = source.iter().map(|&p| p + DVec2::new(50.0, 30.0)).collect();
    let tps_trans = fit_default(&source, &target_trans);
    assert!(
        tps_trans.bending_energy().abs() < 1e-6,
        "Translation energy: {}",
        tps_trans.bending_energy()
    );

    let angle: f64 = 0.3;
    let (sin_a, cos_a) = angle.libm_sin_cos();
    let target_rot: Vec<DVec2> = source
        .iter()
        .map(|&p| DVec2::new(p.x * cos_a - p.y * sin_a, p.x * sin_a + p.y * cos_a))
        .collect();
    let tps_rot = fit_default(&source, &target_rot);
    assert!(
        tps_rot.bending_energy().abs() < 1e-5,
        "Rotation energy: {}",
        tps_rot.bending_energy()
    );

    let source5 = square_source_5();
    let target_nonaffine = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(0.0, 100.0),
        DVec2::new(100.0, 100.0),
        DVec2::new(60.0, 40.0), // Center pushed to (60,40) -- not affine
    ];
    let tps_na = fit_default(&source5, &target_nonaffine);
    // The centre alone is off, by ±0.2: `α = ∓0.8/(48 ln 2)`, and `2·48 ln 2·α² = 1.28/(48 ln 2)`.
    assert_relative(tps_na.bending_energy(), 1.28 / (48.0 * LN_2));
}

#[test]
fn tps_large_coordinates() {
    let offset = 10_000.0;
    let source = vec![
        DVec2::new(offset, offset),
        DVec2::new(offset + 100.0, offset),
        DVec2::new(offset, offset + 100.0),
        DVec2::new(offset + 100.0, offset + 100.0),
    ];
    let shift = DVec2::new(5.0, 3.0);
    let target: Vec<DVec2> = source.iter().map(|&p| p + shift).collect();

    let tps = fit_default(&source, &target);
    assert_control_points_exact(&tps, &source, &target);

    // Interior: translation is affine, so midpoint should be exact
    // (10050, 10050) + (5, 3) = (10055, 10053)
    let t = tps.transform(DVec2::new(offset + 50.0, offset + 50.0));
    assert_near(t, DVec2::new(offset + 55.0, offset + 53.0), 1e-3);
}

#[test]
fn tps_extreme_coordinates() {
    let offset = 100_000.0;
    let source = vec![
        DVec2::new(offset, offset),
        DVec2::new(offset + 100.0, offset),
        DVec2::new(offset, offset + 100.0),
        DVec2::new(offset + 100.0, offset + 100.0),
        DVec2::new(offset + 50.0, offset + 50.0),
    ];

    let center = DVec2::new(offset + 50.0, offset + 50.0);
    let k = 0.00001;
    let shift = DVec2::new(3.0, -2.0);
    let target: Vec<DVec2> = source
        .iter()
        .map(|&p| {
            let d = p - center;
            let r2 = d.length_squared();
            p + d * (k * r2) + shift
        })
        .collect();

    let tps = fit_default(&source, &target);

    let residuals = tps.compute_residuals(&target);
    let max_residual = residuals.iter().copied().fold(0.0f64, f64::max);
    assert!(max_residual <= EXACT_PX, "Max residual: {max_residual}");

    // source[0] = (100000, 100000): d = (−50, −50), |d|² = 5000, so the field moves it by
    // d·1e-5·5000 = (−2.5, −2.5), and the shift (3, −2) puts it at (100000.5, 99995.5).
    let expected_0 = DVec2::new(100_000.5, 99995.5);
    assert_eq!(target[0], expected_0, "hand-check target[0]");
    let t0 = tps.transform(source[0]);
    // Coordinates of 1e5 round a hundred times coarser than the 1000 px the bound is set for.
    assert_near(t0, expected_0, 100.0 * EXACT_PX);
}

#[test]
fn tps_clustered_points() {
    let source = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(10.0, 0.0),
        DVec2::new(0.0, 10.0),
        DVec2::new(10.0, 10.0),
        DVec2::new(1000.0, 1000.0),
        DVec2::new(1010.0, 1000.0),
        DVec2::new(1000.0, 1010.0),
        DVec2::new(1010.0, 1010.0),
    ];
    let shift = DVec2::new(5.0, 3.0);
    let target: Vec<DVec2> = source.iter().map(|&p| p + shift).collect();

    let tps = fit_default(&source, &target);
    assert_control_points_exact(&tps, &source, &target);

    // Between clusters: pure translation is affine, so (500,500) -> (505,503).
    let t = tps.transform(DVec2::new(500.0, 500.0));
    assert_near(t, DVec2::new(505.0, 503.0), EXACT_PX);
}

/// Batch transform must match single transform and give correct absolute values.
#[test]
fn tps_transform_points_consistency_and_correctness() {
    let source = square_source_4();
    let shift = DVec2::new(10.0, 5.0);
    let target: Vec<DVec2> = source.iter().map(|&p| p + shift).collect();

    let tps = fit_default(&source, &target);

    let test_points = vec![
        DVec2::new(25.0, 25.0),
        DVec2::new(75.0, 25.0),
        DVec2::new(25.0, 75.0),
        DVec2::new(75.0, 75.0),
    ];
    let transformed = tps.transform_points(&test_points);

    assert_eq!(transformed.len(), 4);

    let expected = [
        DVec2::new(35.0, 30.0),
        DVec2::new(85.0, 30.0),
        DVec2::new(35.0, 80.0),
        DVec2::new(85.0, 80.0),
    ];

    for (i, ((&orig, &trans), &exp)) in test_points
        .iter()
        .zip(transformed.iter())
        .zip(expected.iter())
        .enumerate()
    {
        let single = tps.transform(orig);
        assert_eq!(trans, single, "batch vs single {i}");

        assert!(
            trans.abs_diff_eq(exp, EXACT_PX),
            "absolute value {i}: {trans} vs {exp}"
        );
    }
}

#[test]
fn tps_transform_points_empty() {
    let source = square_source_4();
    let target: Vec<DVec2> = source.iter().map(|&p| p + DVec2::new(1.0, 1.0)).collect();
    let tps = fit_default(&source, &target);

    let result = tps.transform_points(&[]);
    assert!(result.is_empty());
}

#[test]
fn tps_accessors() {
    let source = square_source_5();
    let target: Vec<DVec2> = source.iter().map(|&p| p + DVec2::new(1.0, 2.0)).collect();
    let tps = fit_default(&source, &target);

    assert_eq!(tps.control_point_count(), 5);
    assert_eq!(tps.control_points().len(), 5);
}

#[test]
fn tps_many_points() {
    let mut source = Vec::new();
    let mut target = Vec::new();

    for y in (0..=500).step_by(50) {
        for x in (0..=500).step_by(50) {
            let s = DVec2::new(f64::from(x), f64::from(y));
            source.push(s);
            let dx = (s.x * 0.01).libm_sin() * 2.0;
            let dy = (s.y * 0.01).libm_cos() * 2.0;
            target.push(s + DVec2::new(dx, dy));
        }
    }

    let tps = fit_default(&source, &target);
    assert_eq!(tps.control_point_count(), source.len());

    let residuals = tps.compute_residuals(&target);
    let max_residual = residuals.iter().copied().fold(0.0f64, f64::max);
    assert!(max_residual <= EXACT_PX, "Max residual: {max_residual}");

    // Spot-check a specific control point: (200, 300)
    // dx = 2*sin(2.0) = 2*0.909297... = 1.81859...
    // dy = 2*cos(3.0) = 2*(-0.98999...) = -1.97998...
    let expected_dx = 2.0 * 2.0_f64.libm_sin(); // 1.8185948536...
    let expected_dy = 2.0 * 3.0_f64.libm_cos(); // -1.9799849932...
    let t = tps.transform(DVec2::new(200.0, 300.0));
    assert!(
        (t.x - (200.0 + expected_dx)).abs() <= EXACT_PX,
        "Spot x: {} expected {}",
        t.x,
        200.0 + expected_dx
    );
    assert!(
        (t.y - (300.0 + expected_dy)).abs() <= EXACT_PX,
        "Spot y: {} expected {}",
        t.y,
        300.0 + expected_dy
    );
}

#[test]
fn tps_different_translations_produce_different_results() {
    let source = square_source_4();

    let target_a: Vec<DVec2> = source.iter().map(|&p| p + DVec2::new(10.0, 0.0)).collect();
    let target_b: Vec<DVec2> = source.iter().map(|&p| p + DVec2::new(0.0, 10.0)).collect();

    let tps_a = fit_default(&source, &target_a);
    let tps_b = fit_default(&source, &target_b);

    let test_pt = DVec2::new(50.0, 50.0);
    let result_a = tps_a.transform(test_pt);
    let result_b = tps_b.transform(test_pt);

    // A translates in x: (50,50) -> (60,50)
    assert_near(result_a, DVec2::new(60.0, 50.0), EXACT_PX);
    // B translates in y: (50,50) -> (50,60)
    assert_near(result_b, DVec2::new(50.0, 60.0), EXACT_PX);
}

/// A fifth point 10 px off what four agree on bends the spline between them. The four corners move
/// by (5, 3) and the centre by 10 px more on each axis, 0.2 in normalized units, so
/// `α = −0.8/(48 ln 2) = −1/(60 ln 2)`, and the corners hold still under the affine part's
/// `16 ln 2/(60 ln 2) = 4/15`. At (45, 55), normalized (−0.1, 0.1), the bend is
/// `4/15 + α·Σ q₁ᵢ·U(rᵢ)`, on top of the shift's (50, 58).
#[test]
fn tps_extra_control_point_changes_behavior() {
    let source_4 = square_source_4();
    let target_4: Vec<DVec2> = source_4.iter().map(|&p| p + DVec2::new(5.0, 3.0)).collect();
    let four = fit_default(&source_4, &target_4);
    let mut target_5 = target_4;
    target_5.push(DVec2::new(65.0, 63.0));
    let five = fit_default(&square_source_5(), &target_5);

    let point = DVec2::new(45.0, 55.0);
    assert_near(four.transform(point), DVec2::new(50.0, 58.0), EXACT_PX);
    let u = |r_squared: f64| 0.5 * r_squared * r_squared.libm_ln();
    let sum = 2.0 * u(2.02) + u(0.9 * 0.9 * 2.0) + u(1.1 * 1.1 * 2.0) - 4.0 * u(0.02);
    let bend = 50.0 * (4.0 / 15.0 - sum / (60.0 * LN_2));
    assert_relative(bend, 9.682_278_787_085);
    assert_near(
        five.transform(point),
        DVec2::new(50.0 + bend, 58.0 + bend),
        EXACT_PX,
    );
}
