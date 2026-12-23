//! Sub-pixel recovery of noisy stars through an estimated sky: each method lands within the
//! scatter the noise propagates to it, so the error falls with the star's amplitude.

use super::*;
use common::par;
use rayon::prelude::*;

use crate::internals::test_rng::TestRng;

/// One field of round Gaussians on a 0.1 sky with white noise σₙ = 0.01, its sky estimated at the
/// default tile size, each star measured from its nearest pixel at the matched FWHM 4.0, lands
/// within five of the position σ it reports, per axis, by either method. The converged windowed
/// centre is not moved by a flat sky error, whose windowed offset vanishes at the centre, so the
/// reported σ, the pixel noise's alone, bounds it.
///
/// The fit is checked to have converged (a failed fit falls back to the windowed centre) by its
/// FWHM, which replaces the moments' only then.
#[test]
fn noisy_stars_land_within_their_reported_sigma() {
    const NOISE: f32 = 0.01;
    const SKY: f32 = 0.1;
    let fwhm = 4.0f32;
    let sigma = fwhm::to_sigma(fwhm);
    let stars = [
        (DVec2::new(50.0, 50.0), 0.28f32),
        (DVec2::new(100.3, 50.2), 0.28),
        (DVec2::new(50.7, 100.8), 0.28),
        (DVec2::new(150.5, 150.5), 0.28),
        (DVec2::new(100.25, 100.75), 0.28),
        (DVec2::new(40.42, 200.37), 0.14),
        (DVec2::new(100.42, 200.37), 0.08),
        (DVec2::new(160.42, 200.37), 0.055),
    ];
    let mut pixels = Buffer2::new_filled((256, 256), SKY);
    for &(centre, amplitude) in &stars {
        SyntheticStar::new(centre.as_vec2(), amplitude, StarProfile::gaussian(sigma))
            .add_exact(&mut pixels);
    }
    patterns::add_gaussian_noise(pixels.pixels_mut(), NOISE, 42);
    let bg = bg_map::estimate(&pixels, &BgConfig::default());
    let measured = Measured::of(&pixels, &bg);

    for &(centre, amplitude) in &stars {
        let truth = centre.as_vec2().as_dvec2();
        let region = measured.region_at(truth);
        let measure = |centroid_method| {
            let config = MeasurementConfig {
                centroid_method,
                ..Default::default()
            };
            measured
                .measure(&region, &config, fwhm)
                .expect("the star measures")
        };
        let moments = measure(CentroidMethod::WeightedMoments);
        let fit = measure(CentroidMethod::GaussianFit);
        assert_ne!(fit.fwhm, moments.fwhm, "{truth}: the fit converged");

        for (method, star) in [("moments", moments), ("fit", fit)] {
            let error = (star.pos - truth).abs().max_element();
            assert!(
                error <= 5.0 * star.pos_sigma,
                "{truth}, A {amplitude}, {method}: {error} > 5 × {}",
                star.pos_sigma
            );
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Draw {
    windowed: DVec2,
    windowed_variance: f64,
    fit: DVec2,
    fit_variance: f64,
}

/// Both sources of the position σ agree with the scatter they predict, whatever the star's shape
/// and noise: a Gaussian and a Moffat of β 3.5 at a sub-pixel offset, of FWHM 4 and amplitude 0.3,
/// under 1000 fixed-seed draws of the sky's noise σₙ = 0.01, alone and with the star's own photons
/// at 1000 e⁻ a unit, which give the core √(0.3/1000) = 0.017 more. The scatter about the draws'
/// mean, per axis, is a variance from 2000 samples (x and y), so it carries a standard error of
/// `√(2/2000)` = 3.2% of itself; the mean reported σ² must lie within 3 of those, 9.5%. A Gaussian
/// fit to a Moffat is wrong about its shape and still knows its scatter.
#[test]
fn the_position_sigma_matches_the_scatter() {
    const DRAWS: u64 = 1000;
    const SKY_SIGMA: f64 = 0.01;
    let fwhm = 4.0f32;
    let size = USize2::new(32, 32);
    let truth = DVec2::new(16.3, 15.6);
    let grid = MeasureGrid::new(fwhm);
    let profiles = [
        StarProfile::gaussian(fwhm::to_sigma(fwhm)),
        StarProfile::Moffat {
            alpha: fwhm / fwhm::per_alpha(3.5) as f32,
            beta: 3.5,
        },
    ];
    for profile in profiles {
        let clean = SyntheticStar::new(truth.as_vec2(), 0.3, profile).stamp(size, 0.0);
        for electrons_per_unit in [None, Some(1000.0)] {
            let noise = StarNoise {
                bg_sigma: SKY_SIGMA,
                electrons_per_unit,
            };
            // The draws are independent, so they run in parallel; the sums run in seed order.
            let draws: Vec<Draw> = par::into_iter(0..DRAWS)
                .map(|seed| {
                    let mut rng = TestRng::new(seed);
                    let mut residual = clean.clone();
                    for value in residual.pixels_mut() {
                        let sigma = noise.variance(f64::from(*value)).sqrt() as f32;
                        *value += sigma * rng.next_gaussian_f32();
                    }
                    let windowed = WindowedCentroid::measure(
                        &residual,
                        &grid,
                        WindowedInputs {
                            start: truth.round(),
                            offset: 0.0,
                            noise,
                        },
                    )
                    .unwrap();
                    let fit = GaussianFit::new(FitInputs {
                        pixels: &residual,
                        pos: windowed.pos,
                        grid: &grid.stamp,
                        bg: 0.0,
                        noise,
                    })
                    .unwrap();
                    Draw {
                        windowed: windowed.pos,
                        windowed_variance: windowed.sigma * windowed.sigma,
                        fit: fit.pos,
                        fit_variance: fit.pos_sigma * fit.pos_sigma,
                    }
                })
                .collect();
            let ratio = |pos: fn(&Draw) -> DVec2, variance: fn(&Draw) -> f64| {
                let count = DRAWS as f64;
                let mean = draws.iter().map(pos).sum::<DVec2>() / count;
                let scatter = draws
                    .iter()
                    .map(|draw| (pos(draw) - mean).length_squared())
                    .sum::<f64>()
                    / (2.0 * (count - 1.0));
                draws.iter().map(variance).sum::<f64>() / count / scatter
            };
            for (source, ratio) in [
                ("windowed", ratio(|d| d.windowed, |d| d.windowed_variance)),
                ("fit", ratio(|d| d.fit, |d| d.fit_variance)),
            ] {
                assert!(
                    (ratio - 1.0).abs() <= 0.095,
                    "{source}, {profile:?}, {electrons_per_unit:?}: reported/scatter {ratio}"
                );
            }
        }
    }
}
