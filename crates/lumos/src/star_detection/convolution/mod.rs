//! Gaussian convolution for matched filtering in star detection, the technique DAOFIND and
//! SExtractor use to lift faint stars above the noise.
//!
//! A Gaussian along the pixel axes is separable, a row pass and a column pass at O(n×k) for a
//! kernel of k taps rather than O(n×k²); an ellipse at another angle convolves with a 2D kernel.
//! Every pass runs as a vector kernel on the crate's tiers: AVX2 with FMA, NEON, and portable.

pub(crate) mod filter_kernels;
pub(super) mod simd;

use std::f64::consts::FRAC_PI_2;

use crate::math::fwhm;
use crate::math::pixel_gaussian::PixelGaussian;

/// The quarter turns of `angle` when it is the f32 nearest a multiple of π/2, as near to the pixel
/// axes as a stored angle comes.
fn quarter_turns(angle: f32) -> Option<i64> {
    let turns = (f64::from(angle) / FRAC_PI_2).round();
    ((turns * FRAC_PI_2) as f32 == angle).then_some(turns as i64)
}

/// The narrowest FWHM a star is taken to have, in px: anything narrower is a cosmic ray or a hot
/// pixel.
pub(crate) const MIN_FWHM: f32 = 0.5;

/// The widest FWHM a star is taken to have, in px: anything broader is a galaxy, a nebula or an
/// artifact. It bounds a configured matched filter as it bounds an estimated one, whose kernel
/// reaches 3σ.
pub(crate) const MAX_FWHM: f32 = 20.0;

/// The widest kernel's half-width: a star's [`MAX_FWHM`] out to `3σ`, along an ellipse's major axis
/// too.
pub(crate) fn max_kernel_radius() -> usize {
    kernel_radius(fwhm::to_sigma(MAX_FWHM))
}

#[expect(
    clippy::cast_sign_loss,
    reason = "σ derives from a validated, positive FWHM"
)]
fn kernel_radius(sigma: f32) -> usize {
    (3.0 * sigma).ceil() as usize
}

/// Into `kernel`, the 1D Gaussian of `sigma` out to `radius`, each weight the profile's mean over
/// its pixel, normalized to sum to 1.
fn fill_gaussian_kernel_1d(sigma: f32, radius: usize, kernel: &mut Vec<f32>) {
    debug_assert!(sigma > 0.0, "Sigma must be positive");
    let gaussian = PixelGaussian {
        sigma: f64::from(sigma),
    };
    let mean = |i: usize| gaussian.mean_at(i as f64 - radius as f64);
    let sum: f64 = (0..=2 * radius).map(mean).sum();
    kernel.clear();
    kernel.extend((0..=2 * radius).map(|i| (mean(i) / sum) as f32));
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::star_detection::convolution::filter_kernels::{FilterKernels, MatchedFilter};
    use crate::star_detection::convolution::simd::{ConvolveColsRow, ConvolveRow, RowRing};
    use common::{Buffer2, par};
    use rayon::prelude::*;
    use simd::Kernel;

    pub(crate) fn convolve_rows(input: &Buffer2<f32>, output: &mut Buffer2<f32>, kernel: &[f32]) {
        par::chunks_mut(output.pixels_mut(), input.width())
            .enumerate()
            .for_each(|(y, output)| {
                ConvolveRow {
                    input: input.row(y),
                    output,
                    kernel,
                }
                .dispatch();
            });
    }

    /// Every column of `input` convolved with `kernel`, into `output`, mirrored at the top and
    /// bottom.
    pub(crate) fn convolve_cols(input: &Buffer2<f32>, output: &mut Buffer2<f32>, kernel: &[f32]) {
        par::chunks_mut(output.pixels_mut(), input.width())
            .enumerate()
            .for_each(|(y, out_row)| {
                ConvolveColsRow {
                    input: RowRing::plane(input),
                    out_row,
                    y,
                    kernel,
                }
                .dispatch();
            });
    }

    /// The matched filter of `values` in place on fresh kernels, over whole planes, `temp` holding
    /// every row the taps read: the reference a band at a time is held to.
    pub(crate) fn matched_filter_fresh(
        values: &mut Buffer2<f32>,
        filter: MatchedFilter,
        temp: &mut Buffer2<f32>,
    ) {
        let mut kernels = FilterKernels::default();
        let kernel = kernels.matched(filter);
        let size = values.size();
        let width = size.width;
        par::chunks_mut(temp.pixels_mut(), width)
            .zip(par::chunks(values.pixels(), width))
            .for_each(|(ring_row, input)| kernel.ring_row(input, ring_row));
        par::chunks_mut(values.pixels_mut(), width)
            .enumerate()
            .for_each(|(y, output)| kernel.output_row(temp.pixels(), size, y, output));
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
