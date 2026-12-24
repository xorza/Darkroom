use crate::internals::synthetic::metrics::pixel_stats;
use crate::internals::synthetic::noise::*;

/// For Poisson(λ), E = Var = λ. Over N = 200 000 draws the mean's standard error is
/// √(λ/N) = 0.0071 and the variance's is √((μ₄ − λ²)/N) with μ₄ = λ(1 + 3λ): √(210/N) = 0.032.
/// Both bounds are about 6 standard errors.
#[test]
fn poisson_mean_and_variance_small_lambda() {
    let mut rng = Rng::seeded(1);
    let samples: Vec<f32> = (0..200_000).map(|_| poisson(&mut rng, 10.0)).collect();
    let stats = pixel_stats(&samples);
    let (mean, var) = (stats.mean, stats.std * stats.std);
    assert!((mean - 10.0).abs() < 0.045, "mean {mean}");
    assert!((var - 10.0).abs() < 0.2, "var {var}");
    // Poisson is integer-valued.
    assert!(samples.iter().all(|&s| s == s.round()));
}

/// The normal branch at λ = 1000: standard errors √(λ/N) = 0.071 for the mean and
/// √(2λ²/N) = 3.2 for the variance of the near-Gaussian draws; both bounds are about 6 of them.
#[test]
fn poisson_normal_branch_large_lambda() {
    let mut rng = Rng::seeded(2);
    let samples: Vec<f32> = (0..200_000).map(|_| poisson(&mut rng, 1000.0)).collect();
    let stats = pixel_stats(&samples);
    let (mean, var) = (stats.mean, stats.std * stats.std);
    assert!((mean - 1000.0).abs() < 0.45, "mean {mean}");
    assert!((var - 1000.0).abs() < 19.0, "var {var}");
}

#[test]
fn poisson_zero_lambda_is_zero() {
    let mut rng = Rng::seeded(3);
    for _ in 0..10 {
        assert_eq!(poisson(&mut rng, 0.0), 0.0);
    }
}

#[test]
fn shot_noise_preserves_mean_and_sets_variance() {
    // A signal of 0.5 at a full well of 10 000 e has a variance of 0.5/10 000 = 5e-5 a pixel. Over
    // N = 100 000 the mean's standard error is √(5e-5/N) = 2.24e-5 and the variance's 5e-5·√(2/N) =
    // 2.2e-7; each bound is 6 of them.
    let mut rng = Rng::seeded(4);
    let mut pixels = vec![0.5f32; 100_000];
    apply_shot_noise(&mut pixels, 10_000.0, &mut rng);
    let stats = pixel_stats(&pixels);
    let (mean, var) = (stats.mean, stats.std * stats.std);
    assert!((mean - 0.5).abs() < 1.35e-4, "mean {mean}");
    assert!((var - 5e-5).abs() < 1.35e-6, "var {var}");
}

#[test]
fn read_noise_has_expected_sigma() {
    // 5 e at a full well of 10 000 e is a σ of 5e-4, the mean 0. Over N = 100 000 the mean's
    // standard error is σ/√N = 1.58e-6 and the deviation's σ/√(2N) = 1.1e-6; each bound is 6 of
    // them.
    let mut rng = Rng::seeded(5);
    let mut pixels = vec![0.0f32; 100_000];
    ReadNoise {
        sigma_e: 5.0,
        full_well_e: 10_000.0,
    }
    .add_to(&mut pixels, &mut rng);
    let stats = pixel_stats(&pixels);
    let (mean, var) = (stats.mean, stats.std * stats.std);
    assert!(mean.abs() < 1e-5, "mean {mean}");
    assert!((var.sqrt() - 5e-4).abs() < 6.7e-6, "std {}", var.sqrt());
}

#[test]
fn dark_current_adds_expected_pedestal() {
    // 0.1 e/s for 100 s is 10 e, or 1e-3 of a full well of 10 000 e. Over N = 100 000 the mean's
    // standard error is √(10/N)/10 000 = 1e-6; the bound is 6 of them.
    let mut rng = Rng::seeded(6);
    let mut pixels = vec![0.0f32; 100_000];
    DarkCurrent {
        e_per_s: 0.1,
        exposure_s: 100.0,
        full_well_e: 10_000.0,
    }
    .add_to(&mut pixels, &mut rng);
    let mean = pixel_stats(&pixels).mean;
    assert!((mean - 1e-3).abs() < 6e-6, "mean {mean}");
}

#[test]
fn read_noise_zero_is_noop() {
    let mut rng = Rng::seeded(7);
    let mut pixels = vec![0.3f32; 100];
    ReadNoise {
        sigma_e: 0.0,
        full_well_e: 10_000.0,
    }
    .add_to(&mut pixels, &mut rng);
    assert!(pixels.iter().all(|&p| p == 0.3));
}

#[test]
fn poisson_sub_unit_lambda_is_small_integers() {
    // Dark current's own regime, where a draw is 0, 1 or rarely 2. Over N = 200 000 the mean's
    // standard error is √(0.05/N) = 5e-4; the bound is 6 of them.
    let mut rng = Rng::seeded(11);
    let samples: Vec<f32> = (0..200_000).map(|_| poisson(&mut rng, 0.05)).collect();
    let mean = pixel_stats(&samples).mean;
    assert!((mean - 0.05).abs() < 3e-3, "mean {mean}");
    assert!(
        samples
            .iter()
            .all(|&s| s == s.round() && (0.0..=3.0).contains(&s)),
        "sub-unit Poisson should be small integers"
    );
}

#[test]
fn poisson_branch_boundary_at_30() {
    // λ = 30 takes the normal branch, whose mean and variance are λ, the variance 1/12 more for the
    // rounding. Over N = 200 000 the standard errors are √(30/N) = 0.0122 and 30·√(2/N) = 0.095;
    // each bound is 6 of them, and the variance's the 1/12 more.
    let mut rng = Rng::seeded(12);
    let samples: Vec<f32> = (0..200_000).map(|_| poisson(&mut rng, 30.0)).collect();
    let stats = pixel_stats(&samples);
    let (mean, var) = (stats.mean, stats.std * stats.std);
    assert!((mean - 30.0).abs() < 0.074, "mean {mean}");
    assert!((var - 30.0).abs() < 0.66, "var {var}");
}

#[test]
fn shot_noise_variance_scales_with_signal() {
    // A pixel's variance is v/full_well, so 4× the signal has 4× the variance. Each variance's
    // relative standard error over N = 200 000 is √(2/N) = 0.0032, and the ratio's 4·√2 of that,
    // 0.018; the bound is 6 of them.
    let mut rng = Rng::seeded(13);
    let well = 5_000.0;
    let mut dim = vec![0.2f32; 200_000];
    let mut bright = vec![0.8f32; 200_000];
    apply_shot_noise(&mut dim, well, &mut rng);
    apply_shot_noise(&mut bright, well, &mut rng);
    let ratio = (pixel_stats(&bright).std / pixel_stats(&dim).std).libm_powi(2);
    assert!(
        (ratio - 4.0).abs() < 0.11,
        "shot-noise variance must scale with signal: ratio {ratio:.2}"
    );
}
