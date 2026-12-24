//! Denoising: à trous (starlet) wavelet shrinkage of the linear master.
//!
//! [`Denoise`] decomposes each channel into a shift-invariant B3-spline à trous pyramid and takes
//! from each coefficient what its [`Threshold`] rule reads as noise. The kept coefficients plus the
//! untouched coarse residual reconstruct the denoised channel.
//!
//! The rules measure a coefficient against `σ_j`, the noise of its layer. The finest layer's is the
//! channel's white noise σ_I ([`NoisePlane`]) times the layer's response to white noise
//! ([`wavelet::white_noise_sigma`]), the threshold Starck & Murtagh's multiresolution support uses.
//! A coarser layer's is that times one ratio ρ, measured on the second layer: a demosaic and a
//! registration's resampling spread each photosite's noise over its neighbours, which leaves the
//! finest layer near the white figure and raises the others two to three times over it on a color
//! stack. Refused: each layer's own spread, as Siril's per-band option reads it. The coarser the
//! layer, the more nebula it holds, and a σ that counts it takes faint filaments for noise.
//!
//! A **linear-domain** operation, run before the stretch, whose non-uniform gain would distort
//! the noise statistics this relies on.

use std::{array, mem};

use common::{Buffer2, Introspect, IntrospectEnum, PerWorker, par};
use rayon::prelude::*;

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::image::SAMPLES_PER_BLOCK;
use crate::image::linear_image::{LinearImage, PlanesWithFlags};
use crate::image::metadata::derived_facts::Edit;
use crate::image_ops::denoise::simd::{ShrinkRow, WINDOW};
use crate::image_ops::error::OpError;
use crate::math::wavelet;
use crate::noise::mrs_noise::NoisePlane;
use crate::noise::{CLIP_SIGMAS, K_SIGMA_RESPONSE};
use ::simd::Kernel;
use common::{Libm, USize2};

mod simd;

/// The passes of the second layer's clip at most, as `NoisePlane` bounds its own.
const LAYER_CLIP_ITERATIONS: usize = 50;

/// The least side in pixels of the tiles the second layer's noise is measured in: 4096 samples
/// give a tile's to about 2 %.
const LAYER_TILE: usize = 128;

/// The step between the pixels sampled each way: the second layer's kernels reach 2 pixels a tap,
/// so its coefficients repeat most of what their neighbours say.
const LAYER_STRIDE: usize = 2;

/// ρ at most: what a photosite spread evenly over 3 × 3 output pixels gives, the widest a
/// resampling spreads one (a drizzle to a third of the pixel at a whole drop), by the layers'
/// exact responses. A layer that reads more holds structure over the whole frame.
const MAX_CORRELATION: f32 = 3.31;

/// How a wavelet coefficient `w` is attenuated against its layer's threshold `t = k·σ_j`.
///
/// `type_id` is this enum's identity to an introspecting consumer; that
/// consumer stores it, so it is fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "542a0fa0-25ff-4839-b309-acbe65d93a84")]
pub enum Threshold {
    /// Keep coefficients with `|w| ≥ t` unchanged, zero the rest. Preserves photometry of strong
    /// features but can ring around bright stars.
    Hard,
    /// Shrink every coefficient toward zero by `t` (`sign(w)·max(|w|−t, 0)`). Smoother, less
    /// ringing, and `t` off the top of every star.
    Soft,
    /// Shrink a coefficient by how far it, its parent in the next layer and its 7 × 7
    /// neighbourhood stand above the noise, so structure keeps its height and noise goes: Şendur
    /// and Selesnick's bivariate shrinkage with local variance (IEEE SPL 9(12), 2002), as Siril's
    /// wavelet denoise runs it. `k` scales the noise it assumes, 3 the measured one.
    Bivariate,
}

/// Wavelet denoise of a *linear* image in place: à trous starlet shrinkage, per channel.
///
/// Safe on any size: the scale count is clamped to what the dimensions support.
#[derive(Debug, Clone, Copy, Introspect)]
#[config(type_id = "ab942729-dc49-4518-aae4-9008bd33cea1")]
pub struct Denoise {
    /// Number of wavelet scales `J`; scale `j` targets structure ~`2^j` px wide. More scales reach
    /// larger mottle at the cost of touching real extended signal. Clamped to what the image size
    /// supports.
    #[config(
        help = "Wavelet scales cleaned, each twice as wide as the one before. More of them reach larger mottle and touch faint broad signal.",
        min = 1
    )]
    pub scales: usize,
    /// Threshold in units of each scale's noise σ. Under [`Threshold::Hard`], `k = 3` keeps only
    /// coefficients with a <0.27% chance of being pure noise; higher `k` smooths more aggressively.
    #[config(
        help = "How many sigmas of noise a detail must exceed to be kept, above 0. A higher one smooths more."
    )]
    pub k: f32,
    #[config(
        help = "Hard keeps a detail over the threshold whole, Soft lowers each by it, Bivariate weighs a detail by its surroundings."
    )]
    pub threshold: Threshold,
    /// Blend of the denoised result with the original, in `[0, 1]`: `1` = full denoise, `0` =
    /// no-op. Applied as a fraction of the removed noise, so it's a single global strength dial.
    #[config(
        help = "Share of the noise removed: 0 leaves the image as it is, 1 removes all that was found.",
        min = 0.0,
        max = 1.0
    )]
    pub strength: f32,
}

impl Default for Denoise {
    fn default() -> Self {
        Self {
            scales: 4,
            k: 3.0,
            threshold: Threshold::Bivariate,
            strength: 1.0,
        }
    }
}

impl Denoise {
    /// Denoise every channel of `image` in place via starlet wavelet shrinkage.
    ///
    /// # Errors
    /// [`OpError::Config`] on out-of-range parameters.
    pub fn apply(&self, image: &mut LinearImage) -> Result<(), OpError> {
        self.validate()?;
        if self.strength == 0.0 {
            return Ok(());
        }
        let size = image.size();
        let scales = self.scales.min(wavelet::max_scales(size));
        let mut smooths = Smooths::new(size);
        let PlanesWithFlags { planes, flags } = image.planes_mut_with_flags(Edit::KeepsScale);
        let excluded = |idx: usize| flags.is_some_and(|flags| flags.is_flagged(idx));
        for plane in planes {
            let sigma = NoisePlane {
                samples: plane,
                excluded,
            }
            .sigma();
            if sigma > 0.0 {
                self.denoise_channel(plane, sigma, excluded, scales, &mut smooths);
            }
        }
        Ok(())
    }

    /// Denoise one channel of white-noise `sigma` in place over `scales` scales: reconstructs
    /// `c_J + Σ kept(w_j)` without materializing all planes, starting from the original (`c_0`) and
    /// subtracting only the *removed* noise per scale, so the coarse residual `c_J` is preserved
    /// (`c_0 = c_J + Σ w_j`).
    fn denoise_channel(
        &self,
        plane: &mut Buffer2<f32>,
        mut sigma: f32,
        excluded: impl Fn(usize) -> bool + Sync,
        scales: usize,
        smooths: &mut Smooths,
    ) {
        smooths.fine.pixels_mut().copy_from_slice(plane);
        wavelet::atrous_smooth(&smooths.fine, &mut smooths.smooth, 1);
        for scale in 0..scales {
            let last = scale + 1 == scales;
            if !last {
                wavelet::atrous_smooth(&smooths.smooth, &mut smooths.coarse, 2 << scale);
            }
            if scale == 1 {
                let correlation = smooths.layer_sigma(&excluded) / (sigma * white(1));
                sigma *= correlation.clamp(1.0, MAX_CORRELATION);
            }
            let threshold = self.k * sigma * white(scale);
            match self.threshold {
                Threshold::Hard => {
                    self.attenuate(plane, smooths, |w| hard(w, threshold));
                }
                Threshold::Soft => self.attenuate(plane, smooths, |w| soft(w, threshold)),
                Threshold::Bivariate => {
                    self.shrink(plane, smooths, (threshold / 3.0).libm_powi(2), last);
                }
            }
            smooths.advance();
        }
    }

    /// Take from `plane` what `kept` leaves out of each coefficient of the layer `smooths` holds.
    fn attenuate(
        &self,
        plane: &mut Buffer2<f32>,
        smooths: &Smooths,
        kept: impl Fn(f32) -> f32 + Sync,
    ) {
        let strength = self.strength;
        par::chunks_mut(plane.pixels_mut(), SAMPLES_PER_BLOCK)
            .zip(par::chunks(smooths.fine.pixels(), SAMPLES_PER_BLOCK))
            .zip(par::chunks(smooths.smooth.pixels(), SAMPLES_PER_BLOCK))
            .for_each(|((plane, fine), smooth)| {
                for ((p, &fine), &smooth) in plane.iter_mut().zip(fine).zip(smooth) {
                    let w = fine - smooth;
                    *p -= strength * (w - kept(w));
                }
            });
    }

    /// [`Threshold::Bivariate`] on the layer `smooths` holds, of `noise_variance`: the `last` layer
    /// has no parent.
    fn shrink(&self, plane: &mut Buffer2<f32>, smooths: &Smooths, noise_variance: f32, last: bool) {
        let Smooths {
            fine,
            smooth,
            coarse,
        } = smooths;
        let coarse = if last { smooth } else { coarse };
        let (width, height) = (plane.width(), plane.height());
        let energies = PerWorker::new(|| vec![0.0f32; ShrinkRow::scratch_len(width)]);
        par::chunks_mut(plane.pixels_mut(), width)
            .enumerate()
            .for_each(|(y, out)| {
                let rows: [usize; WINDOW] = array::from_fn(|row| {
                    wavelet::reflect(
                        y as isize + row as isize - (WINDOW / 2) as isize,
                        height as isize,
                    )
                });
                ShrinkRow {
                    fine: rows.map(|row| fine.row(row)),
                    smooth: rows.map(|row| smooth.row(row)),
                    coarse: coarse.row(y),
                    noise_variance,
                    strength: self.strength,
                    energy: &mut energies.get(),
                    out,
                }
                .dispatch();
            });
    }

    fn validate(&self) -> Result<(), InvalidConfigField> {
        ConfigField::count("denoise scales", self.scales)
            .must_be("at least 1", self.scales >= 1)?;
        ConfigField::new("denoise k", self.k)
            .finite_and("finite and positive", |value| value > 0.0)?;
        ConfigField::new("denoise strength", self.strength)
            .finite_and("finite and in [0, 1]", |value| (0.0..=1.0).contains(&value))
    }
}

/// What [`Threshold::Hard`] keeps of `w`.
#[inline]
const fn hard(w: f32, threshold: f32) -> f32 {
    if w.abs() >= threshold { w } else { 0.0 }
}

/// What [`Threshold::Soft`] keeps of `w`.
#[inline]
const fn soft(w: f32, threshold: f32) -> f32 {
    (w.abs() - threshold).max(0.0).copysign(w)
}

/// Layer `scale`'s response to unit white noise.
fn white(scale: usize) -> f32 {
    wavelet::white_noise_sigma(scale) as f32
}

/// Three smooths in a row, `c_j`, `c_{j+1}` and `c_{j+2}`: detail layer `w_j = c_j − c_{j+1}` and
/// its parent `w_{j+1}`. Allocated once and shared across channels.
#[derive(Debug)]
struct Smooths {
    fine: Buffer2<f32>,
    smooth: Buffer2<f32>,
    coarse: Buffer2<f32>,
}

impl Smooths {
    fn new(size: USize2) -> Self {
        Self {
            fine: Buffer2::new_default(size),
            smooth: Buffer2::new_default(size),
            coarse: Buffer2::new_default(size),
        }
    }

    /// Move to the next layer; `coarse` then holds a plane to write over.
    const fn advance(&mut self) {
        mem::swap(&mut self.fine, &mut self.smooth);
        mem::swap(&mut self.smooth, &mut self.coarse);
    }

    /// The noise σ of the layer held, over the pixels `excluded` does not name: the quieter
    /// quartile of its tiles', each an iterated 3σ clip about zero, a detail layer's mean. Structure
    /// raises the tiles it lies in, and leaves the figure while a quarter of the frame is sky. `0`
    /// where no tile keeps half its pixels.
    fn layer_sigma(&self, excluded: impl Fn(usize) -> bool + Sync) -> f32 {
        let size = self.fine.size();
        let count = USize2::new(
            (size.width / LAYER_TILE).max(1),
            (size.height / LAYER_TILE).max(1),
        );
        let bound = |tile: usize, tiles: usize, extent: usize| tile * extent / tiles;
        let mut sigmas: Vec<f32> = par::into_iter(0..count.pixel_count())
            .filter_map(|tile| {
                let (tx, ty) = (tile % count.width, tile / count.width);
                let rows =
                    bound(ty, count.height, size.height)..bound(ty + 1, count.height, size.height);
                let cols =
                    bound(tx, count.width, size.width)..bound(tx + 1, count.width, size.width);
                let sampled = rows.len().div_ceil(LAYER_STRIDE) * cols.len().div_ceil(LAYER_STRIDE);
                let mut energies = Vec::with_capacity(sampled);
                for y in rows.step_by(LAYER_STRIDE) {
                    let (fine, smooth) = (self.fine.row(y), self.smooth.row(y));
                    energies.extend(
                        cols.clone()
                            .step_by(LAYER_STRIDE)
                            .filter(|x| !excluded(y * size.width + x))
                            .map(|x| f64::from(fine[x] - smooth[x]).libm_powi(2)),
                    );
                }
                (2 * energies.len() >= sampled)
                    .then(|| (clipped_mean(&energies).sqrt() / K_SIGMA_RESPONSE) as f32)
            })
            .collect();
        if sigmas.is_empty() {
            return 0.0;
        }
        let quartile = (sigmas.len() - 1) / 4;
        *sigmas.select_nth_unstable_by(quartile, f32::total_cmp).1
    }
}

/// The mean of the `energies`, not empty, within 9 times it: an iterated 3σ clip about zero.
fn clipped_mean(energies: &[f64]) -> f64 {
    let mut mean = f64::INFINITY;
    for _ in 0..LAYER_CLIP_ITERATIONS {
        let limit = CLIP_SIGMAS * CLIP_SIGMAS * mean;
        let (mut sum, mut count) = (0.0, 0usize);
        for &energy in energies {
            if energy <= limit {
                sum += energy;
                count += 1;
            }
        }
        // The mean is within 9 times itself, so a clip never takes every value.
        let next = sum / count as f64;
        if next == mean {
            break;
        }
        mean = next;
    }
    mean
}

#[cfg(test)]
mod tests;
