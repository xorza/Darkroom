//! Physical sensor-noise model in normalized full-well units: `1.0` is the sensor's full well and a
//! value `v` is `v * full_well_e` electrons.
//!
//! Noise is Poisson shot noise on the collected charge plus Gaussian read noise, which makes a
//! source's SNR mean what the detector's thresholds assume. A fixture that wants one constant σ
//! uses `patterns::add_gaussian_noise`.

use crate::internals::test_rng::TestRng;
use common::Libm;

/// Draws a Poisson sample with mean `lambda`: Knuth's multiplicative method below 30, above it a
/// Gaussian `N(λ, λ)` (clamped ≥ 0, rounded), which agrees to well under a percent and avoids
/// Knuth's ~λ loop iterations per sample.
fn poisson(rng: &mut TestRng, lambda: f32) -> f32 {
    if lambda <= 0.0 {
        return 0.0;
    }
    if lambda < 30.0 {
        // Knuth: count uniform draws until their product drops below e^-λ.
        let threshold = (-lambda).libm_exp();
        let mut k = 0u32;
        let mut product = 1.0f32;
        loop {
            k += 1;
            product *= rng.next_f32();
            if product <= threshold {
                break;
            }
        }
        (k - 1) as f32
    } else {
        (lambda + lambda.sqrt() * rng.next_gaussian_f32())
            .max(0.0)
            .round()
    }
}

/// Applies Poisson shot noise in place: each pixel `v` is resampled from Poisson(`v * full_well_e`)
/// and converted back. The mean is preserved; the variance is `v / full_well_e`.
pub(crate) fn apply_shot_noise(pixels: &mut [f32], full_well_e: f32, rng: &mut TestRng) {
    assert!(full_well_e > 0.0, "full_well_e must be positive");
    for p in pixels.iter_mut() {
        let electrons = (*p * full_well_e).max(0.0);
        *p = poisson(rng, electrons) / full_well_e;
    }
}

/// Gaussian read noise of `sigma_e` electrons on a sensor of `full_well_e`: a normalized σ of
/// `sigma_e / full_well_e`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadNoise {
    pub(crate) sigma_e: f32,
    pub(crate) full_well_e: f32,
}

impl ReadNoise {
    pub(crate) fn add_to(self, pixels: &mut [f32], rng: &mut TestRng) {
        let Self {
            sigma_e: read_noise_e,
            full_well_e,
        } = self;
        assert!(full_well_e > 0.0, "full_well_e must be positive");
        if read_noise_e <= 0.0 {
            return;
        }
        let sigma = read_noise_e / full_well_e;
        for p in pixels.iter_mut() {
            *p += rng.next_gaussian_f32() * sigma;
        }
    }
}

/// A Poisson-distributed dark-current pedestal of mean `e_per_s · exposure_s` electrons per pixel,
/// on a sensor of `full_well_e`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DarkCurrent {
    pub(crate) e_per_s: f32,
    pub(crate) exposure_s: f32,
    pub(crate) full_well_e: f32,
}

impl DarkCurrent {
    pub(crate) fn add_to(self, pixels: &mut [f32], rng: &mut TestRng) {
        let Self {
            e_per_s: dark_current_e_per_s,
            exposure_s,
            full_well_e,
        } = self;
        assert!(full_well_e > 0.0, "full_well_e must be positive");
        let lambda = dark_current_e_per_s * exposure_s;
        if lambda <= 0.0 {
            return;
        }
        for p in pixels.iter_mut() {
            *p += poisson(rng, lambda) / full_well_e;
        }
    }
}

#[cfg(test)]
mod tests;
