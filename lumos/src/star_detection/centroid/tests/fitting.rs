use common::par;
use rayon::prelude::*;

use super::*;

/// Every centroid method over a 10 × 10 grid of sub-pixel offsets in 0.1 px steps, each fit seeded
/// at the pixel nearest the star; the cells are independent, so they run in parallel.
///
/// The profile fits are handed samples of their own model, so they must land on the truth to the
/// f32 rounding of the samples (≤ 1e-6 px; see `gaussian_fit`'s `RecoveryCase`) and converge.
/// `measure_star`'s moments start at the seed and a plain fixed-point step contracts by ½ at the
/// matched window (see `convergence`), so the converged centre is within the start's error times
/// 2⁻¹⁰ = 9.8e-4, with 1% for the sampling.
#[test]
fn every_method_on_a_sub_pixel_grid() {
    let size = USize2::new(32, 32);
    let fwhm = fwhm::from_sigma(2.5);
    let moments = MeasurementConfig {
        centroid_method: CentroidMethod::WeightedMoments,
        ..Default::default()
    };
    par::into_iter(0..100).for_each(|cell| {
        let (dx, dy) = (cell / 10, cell % 10);
        // The star sits where its f32 centre rounds 16 + 0.1·k to.
        let truth = DVec2::new(16.0 + f64::from(dx) * 0.1, 16.0 + f64::from(dy) * 0.1)
            .as_vec2()
            .as_dvec2();
        let seed = truth.round();

        let gaussian =
            SyntheticStar::new(truth.as_vec2(), 1.0, StarProfile::gaussian(2.5)).stamp(size, 0.1);
        let fit = GaussianFit::new(FitInputs {
            pixels: &gaussian,
            pos: seed,
            grid: &StampGrid::new(8),
            bg: 0.1,
            noise: StarNoise::white(0.01),
        })
        .expect("the Gaussian fit lands");
        assert!(
            (fit.pos - truth).length() <= 1e-6,
            "Gaussian at {truth}: {}",
            fit.pos
        );

        let moffat = SyntheticStar::new(
            truth.as_vec2(),
            1.0,
            StarProfile::Moffat {
                alpha: 2.5,
                beta: 2.5,
            },
        )
        .stamp(size, 0.1);
        let beta = 2.5;
        let fit = MoffatFit::new(
            FitInputs {
                pixels: &moffat,
                pos: seed,
                grid: &StampGrid::new(8),
                bg: 0.1,
                noise: StarNoise::white(0.01),
            },
            beta,
        )
        .expect("the Moffat fit lands");
        assert!(
            (fit.pos - truth).length() <= 1e-6,
            "Moffat at {truth}: {}",
            fit.pos
        );

        let measured = Measured::flat(&gaussian, 0.1, 0.01);
        let star = measured
            .measure(&measured.region_at(seed), &moments, fwhm)
            .expect("the moments measure");
        let bound = 1.01 * (seed - truth).length() * 0.5f64.libm_powi(10);
        assert!(
            (star.pos - truth).length() <= bound,
            "moments at {truth}: {} against {bound}",
            star.pos
        );
    });
}

/// A star of FWHM 20, the widest a filter is made for, measured at that FWHM: its stamp of 35 px
/// spans 4.1σ, so its cut wings pull the centre by under 0.001 px at any phase, and the widths read
/// the star's own to 1e-3. A stamp of 15 px, 1.8σ, would lose a fifth of the flux
/// [`StampMetrics`] sums: `1 − exp(−(35/8.493)²/2)` = 0.99979 of it is in the circle.
#[test]
fn the_widest_star_is_measured_whole() {
    const FWHM: f32 = 20.0;
    let sigma = fwhm::to_sigma(FWHM);
    let amplitude = 0.5f32;
    for phase in [(0.0, 0.0), (0.3, -0.4), (0.5, 0.2)] {
        let truth = (DVec2::splat(80.0) + DVec2::from(phase)).as_vec2();
        let pixels = SyntheticStar::new(truth, amplitude, StarProfile::gaussian(sigma))
            .stamp(USize2::new(160, 160), 0.1);
        let measured = Measured::flat(&pixels, 0.1, 0.01);
        let truth = truth.as_dvec2();
        let star = measured
            .measure(
                &measured.region_at(truth.round()),
                &MeasurementConfig::default(),
                FWHM,
            )
            .expect("the star measures");
        assert!(
            (star.pos - truth).length() <= 1e-3,
            "at {truth}: {}",
            star.pos
        );
        assert!(
            (star.fwhm - FWHM).abs() <= 1e-3 * FWHM,
            "FWHM {}",
            star.fwhm
        );
        let total = std::f64::consts::TAU * f64::from(amplitude) * f64::from(sigma).libm_powi(2);
        let held = f64::from(star.flux) / total;
        assert!((held - 0.999_79).abs() <= 1e-4, "{held} of the flux");
    }
}

/// The moment metrics of noiseless Gaussian stars at the stamp `measure_star` would give them.
///
/// The pixels hold the profile convolved with the unit box. The windowed covariance deconvolves its
/// window exactly for a Gaussian and removes the box's variance 1/12; FWHM and eccentricity then
/// read [`MomentReading`] to its second order: 1e-5 of the FWHM. A round star's eccentricity,
/// √(1 − λ₂/λ₁), turns a rounding δ in the ratio into √δ: ≤ 3e-4, and an elongated one's moves with
/// the second order, ≤ 1e-5. A round star reads 0 on both roundness metrics; an elongated one reads
/// photutils' `roundness2` and `roundness1` of the same f32 samples' 7 × 7 DAOFIND cutout for the
/// PSF of [`TEST_EXPECTED_FWHM`], from its marginal fit and quadrant slices reproduced in numpy,
/// to 1e-6: a ulp of f32 `exp` in a sample and the f32 result. Sharpness is the peak over the 3 × 3
/// core: for a round star on a pixel centre, each axis' mean over the centre pixel over its mean
/// over three, `(erf(1/(2σ√2)) / erf(3/(2σ√2)))²`.
#[test]
fn moment_metrics_of_gaussian_stars() {
    let size = USize2::new(128, 128);
    let at = DVec2::splat(64.0);
    for (sigma_x, sigma_y, ground, sround) in [
        (1.5f32, 1.5f32, 0.0, 0.0),
        (2.0, 2.0, 0.0, 0.0),
        (2.5, 2.5, 0.0, 0.0),
        (3.0, 3.0, 0.0, 0.0),
        (3.5, 3.5, 0.0, 0.0),
        (4.0, 4.0, 0.0, 0.0),
        (3.0, 2.0, -0.655_471, -0.082_431_98),
        (4.0, 2.0, -1.081_322_3, -0.111_348_47),
        (2.0, 4.0, 1.081_322_3, 0.111_348_47),
    ] {
        let profile = StarProfile::Gaussian {
            sigma_x,
            sigma_y,
            angle: 0.0,
        };
        let pixels = SyntheticStar::new(at.as_vec2(), 0.8, profile).stamp(size, 0.1);
        let radius = measure_grid::stamp_radius(fwhm::from_sigma(sigma_x.max(sigma_y)));
        let star = Measured::flat(&pixels, 0.1, 0.01)
            .compute(at, radius)
            .expect("a star");

        let label = format!("σ {sigma_x} × {sigma_y}");
        let MomentReading { fwhm, eccentricity } = MomentReading::of(sigma_x, sigma_y);
        assert!(
            (star.fwhm - fwhm).abs() <= 1e-5 * fwhm,
            "{label}: FWHM {} against {fwhm}",
            star.fwhm
        );
        let bound = if sigma_x == sigma_y { 3e-4 } else { 1e-5 };
        assert!(
            (star.eccentricity - eccentricity).abs() <= bound,
            "{label}: eccentricity {} against {eccentricity}",
            star.eccentricity
        );
        assert!(
            (star.roundness.ground - ground).abs() <= 1e-6
                && (star.roundness.sround - sround).abs() <= 1e-6,
            "{label}: {:?}",
            star.roundness
        );
        if sigma_x == sigma_y {
            let scale = 1.0 / (f64::from(sigma_x) * std::f64::consts::SQRT_2);
            let axis = (0.5 * scale).libm_erf() / (1.5 * scale).libm_erf();
            let sharpness = (axis * axis) as f32;
            assert!(
                (star.sharpness - sharpness).abs() <= 1e-6,
                "{label}: sharpness {}",
                star.sharpness
            );
        }
    }
}

/// Both profile fits accept or reject a centre through one predicate, so its bounds are pinned
/// once here.
#[test]
fn fit_plausibility_rejects_non_finite_and_keeps_its_bounds() {
    use crate::star_detection::centroid::profile_problem::fit_is_plausible;

    let at = DVec2::splat(8.0);
    let radius = 8usize;
    assert!(fit_is_plausible(at, at, radius));

    // `max_element` skips a NaN lane, so a NaN x beside a finite y must still be caught.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(
            !fit_is_plausible(DVec2::new(bad, 8.0), at, radius),
            "x = {bad}"
        );
        assert!(
            !fit_is_plausible(DVec2::new(8.0, bad), at, radius),
            "y = {bad}"
        );
    }

    // A centre exactly `stamp_radius` away on either axis is still inside; beyond it is not.
    assert!(fit_is_plausible(DVec2::new(16.0, 8.0), at, radius));
    assert!(fit_is_plausible(DVec2::new(8.0, 0.0), at, radius));
    assert!(!fit_is_plausible(DVec2::new(16.01, 8.0), at, radius));
    assert!(!fit_is_plausible(DVec2::new(8.0, -0.01), at, radius));
}
