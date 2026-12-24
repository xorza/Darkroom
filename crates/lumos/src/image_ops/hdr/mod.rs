//! HDR multiscale dynamic-range compression.
//!
//! Reveals detail in an overexposed bright region by compressing the **large-scale** brightness
//! while preserving fine detail. After Durand & Dorsey (2002), the compression acts on the base
//! layer in the log domain: the à trous starlet residual of the log intensity is attenuated toward
//! its mean and the detail layers are left. The result is a smooth factor on each pixel, so a pixel
//! stays positive and keeps its ratio to its neighbours; a linear base compressed by subtraction
//! instead takes a faint halo below black and turns near-black noise into color speckle. A
//! **display-domain** (post-stretch) operation, streaming [`crate::math::wavelet::atrous_smooth`];
//! see [`Hdr::compress`] for why the layer pyramid is never materialized.

use std::mem;

use ::simd::Kernel;
use common::{Buffer2, Introspect, par};
use rayon::prelude::*;

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::image::SAMPLES_PER_BLOCK;
use crate::image::intensity::Intensity;
use crate::image::linear_image::LinearImage;
use crate::image_ops::error::OpError;
use crate::image_ops::hdr::simd::{CompressFactor, LogIntensity};
use crate::math::{sum, wavelet};

/// The least intensity the log base reads: one 16-bit display step. The floor bounds the factor a
/// pixel takes by `65536^amount`.
const LOG_FLOOR: f32 = 1.0 / 65536.0;

/// Multiscale dynamic-range compression of a *stretched* (display-domain) image in place, computed
/// on the combined intensity with channels rescaled hue-preservingly.
#[derive(Debug, Clone, Copy, Introspect)]
#[config(type_id = "36babf1d-0fda-4d5d-b4c6-ed4c13ebff6b", name = "HDR")]
pub struct Hdr {
    /// Number of wavelet scales. Structures coarser than ~`2^scales` px live in the residual and
    /// get compressed. *More* scales → only the very largest structures compress. Clamped to what
    /// the image size supports.
    #[config(
        help = "Wavelet scales kept as detail. With more of them, only larger structures are compressed.",
        min = 1
    )]
    pub scales: usize,
    /// Compression strength in `[0, 1]`: `0` = no-op, `1` = large-scale brightness flattened to
    /// its geometric mean.
    #[config(
        help = "How far the brightness of large structures is evened out: 0 leaves the image as it is, 1 makes it flat.",
        min = 0.0,
        max = 1.0
    )]
    pub amount: f32,
}

impl Default for Hdr {
    fn default() -> Self {
        Self {
            scales: 6,
            amount: 0.5,
        }
    }
}

impl Hdr {
    /// Compress the dynamic range of `image` in place.
    ///
    /// # Errors
    /// [`OpError::Config`] on out-of-range parameters; [`OpError::NoData`] when every pixel holds
    /// a fill.
    pub fn apply(&self, image: &mut LinearImage) -> Result<(), OpError> {
        self.validate()?;
        if self.amount == 0.0 {
            return Ok(());
        }
        if image.intensity().fill_count() == image.pixel_count() {
            return Err(OpError::NoData);
        }
        image.remap_intensity(|intensity| self.compress(intensity));
        Ok(())
    }

    /// The starlet residual-flattening on the log of the combined intensity plane.
    ///
    /// With `L = ln max(I, LOG_FLOOR)` and the exact starlet identity `L == residual + Σ layers`,
    /// the reconstruction collapses algebraically: `L′ = L − amount·(residual − mean)`, so
    /// `I′ = I·exp(−amount·(residual − mean))`, the pixel times `(G/B)^amount`, with
    /// `B = exp(residual)` its local geometric mean and `G` the image's. The starlet's kernel is
    /// positive, so the residual lies within the range of `L` and the factor within
    /// `65536^amount`; an intensity at or below zero stays there. Only the smoothed residual is
    /// computed, a streaming à trous over two reused planes, never the layer pyramid (`scales`
    /// full planes at ~100 MB each on a real master).
    ///
    /// A fill has no log, and one read as black would brighten the data beside it, so a frame with
    /// fills is smoothed by normalized convolution (Knutsson and Westin, CVPR 1993): the data and
    /// its mask alike, and the one over the other. A fill keeps its value.
    fn compress(&self, intensity: Intensity<'_>) -> Buffer2<f32> {
        let size = intensity.size();
        let scales = self.scales.min(wavelet::max_scales(size));

        let mut residual = Buffer2::new_default(size);
        par::chunks_mut(residual.pixels_mut(), SAMPLES_PER_BLOCK)
            .enumerate()
            .for_each(|(block, out)| {
                LogIntensity {
                    intensity: intensity.band(block * SAMPLES_PER_BLOCK, out.len()),
                    out,
                }
                .dispatch();
            });
        let mut scratch = Buffer2::new_default(size);
        // Accumulated in f64: a sequential f32 fold over a 24 MP plane drifts by percents. The
        // geometric mean is that of the data, as a border no frame reached would otherwise set the
        // brightness of the whole image.
        let mean = if intensity.fill_count() == 0 {
            smooth(&mut residual, &mut scratch, scales);
            sum::mean_f32(residual.pixels())
        } else {
            smooth_data(&mut residual, &mut scratch, scales, intensity)
        };
        let amount = self.amount;
        par::chunks_mut(residual.pixels_mut(), SAMPLES_PER_BLOCK)
            .enumerate()
            .for_each(|(block, residual)| {
                CompressFactor {
                    intensity: intensity.band(block * SAMPLES_PER_BLOCK, residual.len()),
                    residual,
                    mean,
                    amount,
                }
                .dispatch();
            });
        residual
    }

    fn validate(&self) -> Result<(), InvalidConfigField> {
        ConfigField::count("hdr scales", self.scales).must_be("at least 1", self.scales >= 1)?;
        ConfigField::new("hdr amount", self.amount)
            .finite_and("finite and in [0, 1]", |value| (0.0..=1.0).contains(&value))
    }
}

/// `plane` through `scales` steps of the starlet, by way of `scratch`.
fn smooth(plane: &mut Buffer2<f32>, scratch: &mut Buffer2<f32>, scales: usize) {
    for scale in 0..scales {
        wavelet::atrous_smooth(plane, scratch, 1 << scale);
        mem::swap(plane, scratch);
    }
}

/// [`smooth`] of `plane` over the pixels of `intensity` that hold data, and their mean, which each
/// fill then holds.
fn smooth_data(
    plane: &mut Buffer2<f32>,
    scratch: &mut Buffer2<f32>,
    scales: usize,
    intensity: Intensity<'_>,
) -> f32 {
    let mut weight = Buffer2::new_filled(intensity.size(), 1.0);
    let each_with_weight = |plane: &mut Buffer2<f32>,
                            weight: &mut Buffer2<f32>,
                            each: fn(&mut f32, &mut f32, bool)| {
        par::chunks_mut(plane.pixels_mut(), SAMPLES_PER_BLOCK)
            .zip(par::chunks_mut(weight.pixels_mut(), SAMPLES_PER_BLOCK))
            .enumerate()
            .for_each(|(block, (plane, weight))| {
                let idxs = block * SAMPLES_PER_BLOCK..;
                for ((value, weight), idx) in plane.iter_mut().zip(weight).zip(idxs) {
                    each(value, weight, intensity.is_fill(idx));
                }
            });
    };
    each_with_weight(plane, &mut weight, |value, weight, fill| {
        if fill {
            (*value, *weight) = (0.0, 0.0);
        }
    });
    smooth(plane, scratch, scales);
    smooth(&mut weight, scratch, scales);
    // A pixel's own share keeps the weight at data over 0.
    each_with_weight(plane, &mut weight, |value, weight, fill| {
        if !fill {
            *value /= *weight;
        }
    });
    let mean = data_mean(plane.pixels(), intensity);
    par::iter_mut(plane.pixels_mut())
        .enumerate()
        .filter(|(idx, _)| intensity.is_fill(*idx))
        .for_each(|(_, value)| *value = mean);
    mean
}

/// The mean of the `values` at the pixels of `intensity` that hold data, accumulated in f64 over
/// fixed blocks summed in order, so it does not depend on the thread count.
fn data_mean(values: &[f32], intensity: Intensity<'_>) -> f32 {
    let blocks: Vec<(f64, usize)> = par::chunks(values, SAMPLES_PER_BLOCK)
        .enumerate()
        .map(|(block, values)| {
            let start = block * SAMPLES_PER_BLOCK;
            (start..)
                .zip(values)
                .filter(|&(idx, _)| !intensity.is_fill(idx))
                .fold((0.0, 0), |(sum, count), (_, &value)| {
                    (sum + f64::from(value), count + 1)
                })
        })
        .collect();
    let (sum, count) = blocks
        .into_iter()
        .fold((0.0, 0), |(sum, count), (block_sum, block_count)| {
            (sum + block_sum, count + block_count)
        });
    debug_assert!(count > 0, "an image of fills alone is refused before");
    (sum / count as f64) as f32
}

mod simd;

#[cfg(test)]
mod tests;
