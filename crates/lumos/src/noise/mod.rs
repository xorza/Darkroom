//! Estimators of the white noise in an image, which exclude the signal that a spread measure such
//! as MAD includes.

pub(crate) mod bg_from_gain;
pub(crate) mod binned_samples;
pub(crate) mod ccd_noise;
pub(crate) mod clipped_rms;
pub(crate) mod mosaic_noise_measure;
pub(crate) mod mosaic_sampling;
pub(crate) mod mrs_noise;

/// The standard deviation of a uniform error one ADC step wide, in steps: `1/√12`, rounded to f32.
pub(crate) const QUANTIZATION_SIGMA_PER_STEP: f32 = 0.288_675_13;

/// The clip of the iterated estimators, in σ.
pub(crate) const CLIP_SIGMAS: f64 = 3.0;

/// What an iterated 3σ clip reads for a Gaussian of unit σ: the fixed point of
/// `s = √(1 − 2cφ(c)/(2Φ(c) − 1))` at `c = 3s`, the variance of a normal truncated at `±c`,
/// solved by fixed-point iteration.
pub(crate) const K_SIGMA_RESPONSE: f64 = 0.984_846_186_449_778_8;

#[cfg(feature = "internals")]
pub(crate) mod bench;

#[cfg(test)]
mod tests;
