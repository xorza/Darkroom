use super::*;
use crate::star_detection::centroid::covariance::Cov2;
use crate::star_detection::centroid::stamp::StampFit;

/// `gaussian_fit`'s `EXACT` on a width, scaled by `(A + B) / A` = 1.125 for the sky of 0.1 under
/// stars of 0.8.
const EXACT_FIT: f64 = 5e-6 * 1.125;

/// A converged fit's widths replace the moment-based FWHM and eccentricity: the Gaussian's both,
/// the Moffat's FWHM only (its single α says nothing of elongation, so eccentricity stays the
/// moments').
///
/// Each star is a clean sample of the fitted model, measured at the default seed FWHM 4.0 (stamp
/// radius 7), so the fit lands on the truth: every width to [`EXACT_FIT`] of itself, which moves
/// the FWHM (the equal-area √(w₁w₂) for the Gaussian, 2α√(2^(1/β) − 1) for the Moffat) by no more
/// than that, plus ½ε of the f32 it is reported in. Eccentricity √(1 − λ₂/λ₁) is ill-conditioned
/// at 0: two variances each 2·[`EXACT_FIT`] off read as √(4·[`EXACT_FIT`]), 2.1e-3, and the
/// elongated star's √0.75 moves by λ₂/λ₁ · 4·[`EXACT_FIT`] / (2e) = 3.2e-6.
///
/// The radius-7 stamp cuts the elongated Gaussian and the Moffat's wings widen its moments, which
/// biases neither fit, so where the moments disagree with the truth the reported FWHM is the fit's.
#[test]
fn fits_report_their_own_widths() {
    #[derive(Debug)]
    struct Case {
        name: &'static str,
        profile: StarProfile,
        method: CentroidMethod,
        fwhm: f32,
        eccentricity: Option<f64>,
        moments_biased: bool,
    }
    let cases = [
        Case {
            name: "round Gaussian",
            profile: StarProfile::gaussian(2.0),
            method: CentroidMethod::GaussianFit,
            fwhm: fwhm::from_sigma(2.0),
            eccentricity: Some(0.0),
            moments_biased: false,
        },
        Case {
            name: "elongated Gaussian",
            profile: StarProfile::Gaussian {
                sigma_x: 2.0,
                sigma_y: 4.0,
                angle: 0.0,
            },
            method: CentroidMethod::GaussianFit,
            fwhm: fwhm::from_sigma(8.0f32.sqrt()),
            eccentricity: Some(0.75f64.sqrt()),
            moments_biased: true,
        },
        Case {
            name: "Moffat",
            profile: StarProfile::Moffat {
                alpha: 3.0,
                beta: 2.5,
            },
            method: CentroidMethod::MoffatFit { beta: 2.5 },
            fwhm: fwhm::from_alpha_beta(3.0, 2.5) as f32,
            eccentricity: None,
            moments_biased: true,
        },
    ];
    let pos = DVec2::splat(64.0);
    for case in cases {
        let pixels =
            SyntheticStar::new(pos.as_vec2(), 0.8, case.profile).stamp(USize2::new(128, 128), 0.1);
        let measured = Measured::flat(&pixels, 0.1, 0.01);
        let region = measured.region_at(pos);
        let measure = |centroid_method| {
            let config = MeasurementConfig {
                centroid_method,
                ..Default::default()
            };
            measured
                .measure(&region, &config, 4.0)
                .expect("the star measures")
        };
        let star = measure(case.method);
        let moments = measure(CentroidMethod::WeightedMoments);

        let truth = f64::from(case.fwhm);
        let bound = truth * (EXACT_FIT + f64::from(f32::EPSILON) / 2.0);
        let error = (f64::from(star.fwhm) - truth).abs();
        assert!(
            error <= bound,
            "{}: FWHM {} vs {truth}",
            case.name,
            star.fwhm
        );
        let moments_error = (f64::from(moments.fwhm) - truth).abs();
        assert_eq!(
            moments_error > 1e-3 * truth,
            case.moments_biased,
            "{}: moments FWHM {}",
            case.name,
            moments.fwhm
        );

        let eccentricity = f64::from(star.eccentricity);
        match case.eccentricity {
            Some(0.0) => assert!(
                eccentricity <= (4.0 * EXACT_FIT).sqrt(),
                "{}: eccentricity {eccentricity}",
                case.name
            ),
            Some(expected) => assert!(
                (eccentricity - expected).abs() <= 3.2e-6 + f64::from(f32::EPSILON),
                "{}: eccentricity {eccentricity} vs {expected}",
                case.name
            ),
            None => assert_eq!(star.eccentricity, moments.eccentricity, "{}", case.name),
        }
    }
}

/// Of one Moffat of β 2.5 and FWHM 4 the fit reads the half maximum, and the moments the Gaussian
/// of its windowed second moments, 17 % wider: 4.678 px, from a replay of the window's iteration
/// over the profile at a stamp of radius 7.
#[test]
fn a_moffats_moments_read_wider_than_its_half_maximum() {
    let pos = DVec2::splat(64.0);
    let profile = StarProfile::Moffat {
        alpha: fwhm::to_alpha(4.0, 2.5) as f32,
        beta: 2.5,
    };
    let pixels = SyntheticStar::new(pos.as_vec2(), 0.8, profile).stamp(USize2::new(128, 128), 0.1);
    let measured = Measured::flat(&pixels, 0.1, 0.01);
    let region = measured.region_at(pos);
    for (centroid_method, fwhm, bound) in [
        (CentroidMethod::WeightedMoments, 4.678, 0.01),
        (
            CentroidMethod::MoffatFit { beta: 2.5 },
            4.0,
            4.0 * (EXACT_FIT + f64::from(f32::EPSILON)),
        ),
    ] {
        let config = MeasurementConfig {
            centroid_method,
            ..Default::default()
        };
        let star = measured.measure(&region, &config, 4.0).unwrap();
        let error = (f64::from(star.fwhm) - fwhm).abs();
        assert!(error <= bound, "{centroid_method:?}: {}", star.fwhm);
    }
}

/// The windowed covariance deconvolves its Gaussian window, `C = (C_obs⁻¹ − σ_w⁻²·I)⁻¹`, which is
/// exact for a Gaussian source: it returns the source's own covariance, axes kept apart, from any
/// seed window (one pass already lands, and the rest re-weight by the same answer). The samples
/// here are the Gaussian at the pixel centres, so the source is a Gaussian; a pixel's box is the
/// moment metrics' to remove.
///
/// The stamps keep ≥ 4.67σ of each source along every axis: what they cut and the sampling leave
/// ≤ 3.1e-8 of each variance (measured), under the 1e-7 asserted.
#[test]
fn windowed_covariance_deconvolves_to_the_source() {
    let size = USize2::new(64, 64);
    let pos = DVec2::splat(32.0);
    for (sigma_x, sigma_y, radius) in [(2.5f32, 2.5f32, 12), (3.0, 2.0, 14), (2.0, 3.0, 14)] {
        let profile = StarProfile::Gaussian {
            sigma_x,
            sigma_y,
            angle: 0.0,
        };
        let pixels = Buffer2::from_fn(size, |at| {
            let dx = at.x as f64 - pos.x;
            let dy = at.y as f64 - pos.y;
            profile.shape_at(dx, dy) as f32
        });
        let measured = Measured::flat(&pixels, 0.0, 1.0);
        let (xx, yy) = (
            f64::from(sigma_x).libm_powi(2),
            f64::from(sigma_y).libm_powi(2),
        );
        for seed in [1.0, f64::midpoint(xx, yy), 4.0 * xx.max(yy)] {
            let cov = Cov2::windowed(
                StampAt {
                    residual: &measured.residual,
                    pos,
                    radius,
                },
                0.0,
                seed,
            )
            .expect("a clean Gaussian converges");
            let name = format!("σ ({sigma_x}, {sigma_y}) from seed {seed}");
            assert!((cov.xx / xx - 1.0).abs() <= 1e-7, "{name}: xx {}", cov.xx);
            assert!((cov.yy / yy - 1.0).abs() <= 1e-7, "{name}: yy {}", cov.yy);
            assert!(cov.xy.abs() <= 1e-7 * xx.min(yy), "{name}: xy {}", cov.xy);
        }
    }
}

/// The pixel's 1/12 px² leaves each principal variance, stopping at 0. Resolved on both axes,
/// (2, 1, 0.5), whose minor variance is `(3 − √2)/2` = 0.79, loses it from the diagonal alone. A
/// line along x, (4, 0, 0), and one on the diagonal, (2, 2, 2), both of variance 4 along their
/// length, keep `4 − 1/12` of it and none across: FWHM 0 by their zero area, eccentricity 1, so
/// the filter's eccentricity bound rejects them. A point, 1/24 on each axis, is the zero matrix:
/// FWHM 0, eccentricity 0.
#[test]
fn less_pixel_clamps_each_principal_variance_at_zero() {
    let rho = 1.0 / 12.0;
    let resolved = Cov2 {
        xx: 2.0,
        yy: 1.0,
        xy: 0.5,
    }
    .less_pixel();
    assert_eq!(
        [resolved.xx, resolved.yy, resolved.xy],
        [2.0 - rho, 1.0 - rho, 0.5]
    );

    for (name, line) in [("along x", (4.0, 0.0, 0.0)), ("diagonal", (2.0, 2.0, 2.0))] {
        let (xx, yy, xy) = line;
        let less = Cov2 { xx, yy, xy }.less_pixel();
        assert_eq!(less.det(), 0.0, "{name}: {less:?}");
        assert!(
            (less.trace() - (4.0 - rho)).abs() <= 4.0 * f64::EPSILON,
            "{name}: {less:?}"
        );
        assert_eq!(less.fwhm(), 0.0, "{name}");
        assert_eq!(less.eccentricity(), 1.0, "{name}");
    }

    let point = Cov2 {
        xx: rho / 2.0,
        yy: rho / 2.0,
        xy: 0.0,
    }
    .less_pixel();
    assert_eq!([point.xx, point.yy, point.xy], [0.0; 3]);
    assert_eq!((point.fwhm(), point.eccentricity()), (0.0, 0.0));
}

/// Noise in the wings is what the window is for. At the matched window `σ_w = σ` the weighted
/// moments are σ²/2 per axis and deconvolve back to σ², so noise n moves the axis ratio √(yy/xx) by
/// `2 Σ wᵢ(fyᵢ² − fxᵢ²)nᵢ / (σ² Σ wᵢIᵢ)`, a scatter of `2σₙ √Σ wᵢ²(fyᵢ² − fxᵢ²)² / (σ² Σ wᵢIᵢ)` =
/// 0.0135 on this star. Plain signed moments over the same stamp scatter by
/// `σₙ √Σ(fyᵢ² − fxᵢ²)² / (2σ² Σ Iᵢ)` = 0.100, 7.4 times as much, the failure mode that inflated
/// the eccentricity of round stars. The one draw here lands within 4 of the window's scatter, which
/// plain moments would miss for most draws.
#[test]
fn windowed_covariance_holds_wing_noise_to_its_propagated_scatter() {
    const NOISE: f32 = 0.03;
    let size = USize2::new(64, 64);
    let pos = DVec2::splat(32.0);
    let sigma = 2.5f32;
    let radius = 12;
    let mut pixels =
        SyntheticStar::new(pos.as_vec2(), 1.0, StarProfile::gaussian(sigma)).stamp(size, 0.1);
    patterns::add_gaussian_noise(pixels.pixels_mut(), NOISE, 12345);
    let measured = Measured::flat(&pixels, 0.1, NOISE);

    let sigma_sq = f64::from(sigma).libm_powi(2);
    let mut spread = 0.0;
    let mut weighted_signal = 0.0;
    let arms = -(radius as i32)..=radius as i32;
    for dy in arms.clone() {
        for dx in arms.clone() {
            let weight = (-f64::from(dx * dx + dy * dy) / (2.0 * sigma_sq)).libm_exp();
            spread += (weight * f64::from(dy * dy - dx * dx)).libm_powi(2);
            weighted_signal += weight * weight;
        }
    }
    let scatter = 2.0 * f64::from(NOISE) * spread.sqrt() / (sigma_sq * weighted_signal);

    let cov = Cov2::windowed(
        StampAt {
            residual: &measured.residual,
            pos,
            radius,
        },
        0.0,
        sigma_sq,
    )
    .expect("a noisy Gaussian converges");
    let ratio = (cov.yy / cov.xx).sqrt();
    assert!(
        (ratio - 1.0).abs() <= 4.0 * scatter,
        "axis ratio {ratio}, scatter {scatter}"
    );
}

#[test]
fn inverse_variance_weights_downweight_bright_pixels() {
    // Variance by the CCD equation: σ² + signal/e, with σ = 0.02 (σ² = 4e-4) holding the read
    // noise, and e = 1000 electrons per unit. Weights are the inverse:
    // signal 0.0: 1/4e-4            = 2500
    // signal 0.5: 1/(4e-4 + 5e-4)   ≈ 1111.11
    // signal 1.0: 1/(4e-4 + 1e-3)   ≈ 714.29
    // In f64 from decimal inputs, so within 1e-9 relative.
    let bg = 0.125;
    let noise = StarNoise {
        bg_sigma: 0.02,
        electrons_per_unit: Some(1_000.0),
    };
    for (signal, weight) in [(0.0, 2500.0), (0.5, 1e4 / 9.0), (1.0, 5e3 / 7.0)] {
        let w = 1.0 / noise.variance(signal);
        assert!((w - weight).abs() <= 1e-9 * weight, "signal {signal}: {w}");
    }

    // The same weights reach the fit through `prepare`'s single pass, the only production path to
    // them: a flat stamp 0.5 above the sky (dyadic, so exact) must weigh every pixel as the
    // signal 0.5 above.
    let pixels = Buffer2::new_filled((32, 32), 0.625f32);
    let fit = StampFit::prepare::<6>(FitInputs {
        pixels: &pixels,
        pos: DVec2::splat(16.0),
        grid: &StampGrid::new(3),
        bg: bg as f32,
        noise,
    })
    .expect("stamp at centre");
    let weights = fit.weights.expect("a noise model means a weighted fit");
    assert_eq!(weights.len(), 7 * 7);
    assert!(
        weights
            .iter()
            .all(|&v| (v - 1e4 / 9.0).abs() <= 1e-9 * 1e4 / 9.0),
        "{weights:?}"
    );
}
