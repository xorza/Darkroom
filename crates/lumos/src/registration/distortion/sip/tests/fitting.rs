use super::*;

/// The 50 px grid over `[0, 1000]²` the fits sample.
const STEP_50: Grid = Grid {
    step: 50,
    ..Grid::DEFAULT
};
use crate::registration::estimate::Pairs;
use crate::registration::transform::TransformType;
use common::Rng;
use common::USize2;
use std::f64::consts::PI;

/// A fit needs three pairs per term: orders 2 to 5 have 3, 7, 12 and 18 terms, so 9, 21, 36 and 54
/// pairs.
#[test]
fn required_points_scale_with_order() {
    for (order, terms) in [
        (SipOrder::Two, 3),
        (SipOrder::Three, 7),
        (SipOrder::Four, 12),
        (SipOrder::Five, 18),
    ] {
        assert_eq!(order.required_points(), 3 * terms, "{order:?}");
    }
}

/// The origin must be finite; each refusal names its field.
#[test]
fn invalid_config_returns_error() {
    for (reference_point, field) in [
        (DVec2::new(f64::NAN, 0.0), "SIP reference_point x"),
        (DVec2::new(0.0, f64::INFINITY), "SIP reference_point y"),
    ] {
        let config = SipConfig {
            reference_point: Some(reference_point),
            ..Default::default()
        };
        let invalid: InvalidConfigField = config.validate().unwrap_err();
        assert_eq!(invalid.field, field);
    }
    assert!(SipConfig::default().validate().is_ok());
}

/// Coincident points determine no polynomial: the fit refuses them.
#[test]
fn coincident_points_fit_nothing() {
    let coincident = vec![DVec2::ZERO; 9];
    let weights = vec![1.0; 9];
    let pairs = SipPairs {
        reference: &coincident,
        target: &coincident,
        weights: &weights,
    };
    assert!(
        SipPolynomial::fit_with(
            LinearModel::Affine,
            pairs,
            SipModel {
                order: SipOrder::Two,
                origin: DVec2::ZERO
            }
        )
        .is_none()
    );
}

/// The largest correction over a grid on the frame, corners included: the barrel field's farthest
/// point from the centre is a corner at `d = (−500, −500)`, where `|d|² = 500 000` and the
/// correction `d·k·|d|²` is `(−25, −25)`, of size `25√2`. An undistorted field has none.
#[test]
fn max_correction_is_the_corner_correction() {
    let size = USize2::new(1000, 1000);
    let distorted = fit_field(&barrel(), Grid::DEFAULT, SipOrder::Three);
    let corner = 25.0 * 2f64.sqrt();
    assert!((distorted.max_grid_correction(size, 50.0) - corner).abs() <= EXACT_FIT_PX);
    let flat = fit_field(
        &RadialField { k: 0.0, ..barrel() },
        Grid::DEFAULT,
        SipOrder::Two,
    );
    assert_eq!(flat.max_grid_correction(size, 50.0), 0.0);
    assert!(
        flat.coeffs_u
            .iter()
            .chain(&flat.coeffs_v)
            .all(|&c| c == 0.0)
    );
}

/// Every linear part and its correction fitted together reach the joint optimum: a barrel field
/// before a translation, a 10° and a half turn, a similarity and a sheared affine map,
/// `t = T(r + d(r))`, comes back exactly (`T` and `d` to rounding) at uneven weights, which move
/// nothing on exact pairs. A fit that took `t − T(r)` as the correction would leave `|(J − I)·d|`:
/// 6 px at 10°, 70 px at 180°. Fitting the affine map first leaves part of the field in it, 1 px and more off the truth.
#[test]
fn each_linear_part_and_its_correction_fit_together() {
    let cases = [
        (
            LinearModel::Translation,
            Transform::translation(DVec2::new(12.0, -7.0)),
        ),
        (
            LinearModel::Euclidean,
            Transform::euclidean(DVec2::new(30.0, -20.0), 10f64.to_radians()),
        ),
        (
            LinearModel::Euclidean,
            Transform::euclidean(DVec2::new(1000.0, 1000.0), PI),
        ),
        (
            LinearModel::Similarity,
            Transform::similarity(DVec2::new(-5.0, 9.0), -0.3, 1.02),
        ),
        (
            LinearModel::Affine,
            Transform::affine([1.01, 0.03, 12.0, -0.02, 0.98, -7.0]),
        ),
    ];
    for (model, truth) in cases {
        let field = RadialField {
            transform: truth,
            ..barrel()
        };
        let RadialPairs { reference, target } = field.pairs(STEP_50);
        let weights: Vec<f64> = (0..reference.len()).map(|i| 1.0 + (i % 4) as f64).collect();
        let pairs = SipPairs {
            reference: &reference,
            target: &target,
            weights: &weights,
        };
        let SipFit { transform, sip } = SipPolynomial::fit_with(
            model,
            pairs,
            SipModel {
                order: SipOrder::Three,
                origin: field.centre,
            },
        )
        .unwrap();
        for p in [DVec2::new(700.0, 300.0), DVec2::ZERO, DVec2::splat(1000.0)] {
            assert!(
                transform.apply(p).distance(truth.apply(p)) <= 1e-9,
                "{model:?} transform at {p:?}"
            );
            let miss = (sip.correct(p) - p - field.displacement(p)).length();
            assert!(
                miss <= EXACT_FIT_PX,
                "{model:?} correction at {p:?}: {miss:e}"
            );
        }
    }

    let RadialPairs { reference, target } = RadialField {
        transform: cases[4].1,
        ..barrel()
    }
    .pairs(STEP_50);
    let first = Pairs::unit(&reference, &target)
        .estimate(TransformType::Affine)
        .unwrap();
    let off = (first.apply(DVec2::ZERO) - cases[4].1.apply(DVec2::ZERO)).length();
    assert!(
        off > 1.0,
        "the affine map alone lands {off} px from the truth"
    );
}

/// On pairs no model fits, at uneven weights, a similarity and its correction are at the least of
/// the weighted χ²: moving either of its two coefficients by 1e-4 and refitting the constant and
/// the terms raises it, all four ways. So is a rotation's angle, moved by 1e-4 either way.
#[test]
fn a_noisy_conformal_fit_is_at_the_least_chi_squared() {
    let field = RadialField {
        transform: Transform::similarity(DVec2::new(-5.0, 9.0), -0.3, 1.02),
        ..barrel()
    };
    let RadialPairs {
        reference,
        mut target,
    } = field.pairs(STEP_50);
    let mut rng = Rng::seeded(17);
    for t in &mut target {
        *t += DVec2::new(rng.standard_normal(), rng.standard_normal());
    }
    let weights: Vec<f64> = (0..reference.len()).map(|i| 1.0 + (i % 4) as f64).collect();
    let pairs = SipPairs {
        reference: &reference,
        target: &target,
        weights: &weights,
    };
    let system = SipSystem::new(
        pairs,
        SipModel {
            order: SipOrder::Three,
            origin: field.centre,
        },
    );
    let chi2 = |fit: &SipFit| -> f64 {
        reference
            .iter()
            .zip(&target)
            .zip(&weights)
            .map(|((&r, &t), &w)| w * fit.transform.apply(fit.sip.correct(r)).distance_squared(t))
            .sum()
    };
    let held = |a: f64, b: f64| {
        let linear = DMat2::from_cols_array(&[a, b, -b, a]);
        chi2(&system.fit_fixed(LinearModel::Similarity, linear).unwrap())
    };

    let fit = system.fit_conformal(Scale::Fitted).unwrap();
    let origin = fit.transform.apply(DVec2::ZERO);
    let column = fit.transform.apply(DVec2::X) - origin;
    let least = chi2(&fit);
    assert!((held(column.x, column.y) / least - 1.0).abs() < 1e-9);
    for (da, db) in [(1e-4, 0.0), (-1e-4, 0.0), (0.0, 1e-4), (0.0, -1e-4)] {
        assert!(held(column.x + da, column.y + db) > least, "({da}, {db})");
    }

    let fit = system.fit_conformal(Scale::Unit).unwrap();
    let origin = fit.transform.apply(DVec2::ZERO);
    let column = fit.transform.apply(DVec2::X) - origin;
    let angle = column.y.libm_atan2(column.x);
    let least = chi2(&fit);
    for step in [1e-4, -1e-4] {
        let (sin, cos) = (angle + step).libm_sin_cos();
        assert!(held(cos, sin) > least, "{step}");
    }
}
