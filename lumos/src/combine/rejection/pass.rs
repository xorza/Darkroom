//! [`Pass`]: what one rejection pass sees, and the [`Narrowing`] it gives back.

use std::ops::Range;

use crate::combine::reducer::pixel_samples::NoiseCols;
use crate::combine::rejection::rejection_scale::RejectionScale;
use crate::combine::rejection::scratch_buffers::MethodScratch;
use crate::combine::rejection::sigma_bounds::SigmaBounds;
use crate::math::statistics;
use crate::math::statistics::spread::Spread;

/// One pass over a pixel's sorted samples: the window still kept, and the noise the frames were
/// measured to have there.
#[derive(Debug)]
pub(crate) struct Pass<'a> {
    /// All of the pixel's samples, those in `window` ascending.
    pub(crate) sorted: &'a [f32],
    /// Each sorted sample's gather position, which indexes `noise`.
    pub(crate) poss: &'a [u32],
    pub(crate) window: Range<usize>,
    /// Counts from 0.
    pub(crate) idx: usize,
    pub(crate) min_survivors: usize,
    /// The samples' noise models, by gather position, when the combine gathered them.
    pub(crate) noise: Option<NoiseCols<'a>>,
    /// How far past its noise band a sample may lie, for what the frames show differently there.
    pub(crate) tolerance_floor: f32,
}

/// The window a pass keeps, and the centre that the survivor rule measures nearness from when the
/// window holds too few samples.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Proposal {
    pub(crate) window: Range<usize>,
    pub(crate) centre: f32,
}

/// What a pass decides: one band for every sample, which keeps a run of the sorted window, a band
/// for each sample in units of its own noise, which can keep any subset of it, or nothing more to
/// test.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Narrowing {
    Window(Proposal),
    PerSample(SampleBand),
    /// Nothing left to test: the method ends with the samples it holds.
    Settled,
}

/// A band about `centre` in units of each sample's own noise there.
///
/// A deviation is carried to the least noisy sample's scale, times `least_sigma / σᵢ`, which is
/// exactly 1 where every sample has one σ and never above 1, so no σ near 0 overflows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SampleBand {
    pub(crate) centre: f32,
    /// How far below and above the centre the least noisy sample may lie.
    pub(crate) reach: SigmaBounds,
    pub(crate) least_sigma: f32,
    pub(crate) tolerance_floor: f32,
}

impl SampleBand {
    /// Whether `value`, a sample of noise `sigma`, lies within the band.
    pub(crate) fn keeps(self, sigma: f32, value: f32) -> bool {
        let deviation = value - self.centre;
        let reach = if deviation < 0.0 {
            self.reach.low
        } else {
            self.reach.high
        };
        (deviation.abs() - self.tolerance_floor) * (self.least_sigma / sigma) <= reach
    }
}

/// The σ of the sample at gather `pos` about `centre`: its noise model's, 0 with none gathered,
/// raised to the resolution there.
pub(super) fn sample_sigma(noise: Option<&NoiseCols<'_>>, pos: u32, centre: f32) -> f32 {
    noise
        .map_or(0.0, |noise| noise.variance_at(pos as usize, centre).sqrt())
        .max(Spread::resolution(centre))
}

/// The slope of the least-squares line through ascending `samples` against their normal scores
/// among all of the pixel's samples, which is their σ. The scores are of the full count, so the
/// samples a pass left still measure the σ of the whole, whose tails it cut. Sums run in f64 about
/// the means, so neither cancels.
pub(super) fn rank_sigma(samples: &[f32], scores: &[f64]) -> f32 {
    debug_assert!(samples.is_sorted());
    debug_assert!(samples.len() >= 2);
    debug_assert_eq!(samples.len(), scores.len());
    let count = samples.len() as f64;
    let score_mean = scores.iter().sum::<f64>() / count;
    let sample_mean = samples.iter().map(|&v| f64::from(v)).sum::<f64>() / count;
    let mut score_squares = 0.0f64;
    let mut products = 0.0f64;
    for (&score, &sample) in scores.iter().zip(samples) {
        let score = score - score_mean;
        score_squares += score * score;
        products += score * (f64::from(sample) - sample_mean);
    }
    (products / score_squares) as f32
}

impl Pass<'_> {
    /// The samples still kept, ascending.
    pub(crate) fn samples(&self) -> &[f32] {
        &self.sorted[self.window.clone()]
    }

    /// Keep the samples within `bounds` of `centre`, in units of `sigma`. On sorted samples the
    /// band is one run, so the result is a narrower window.
    pub(crate) fn keep(&self, bounds: SigmaBounds, centre: f32, sigma: f32) -> Proposal {
        debug_assert!(sigma > 0.0);
        let samples = self.samples();
        let low = centre - bounds.low * sigma;
        let high = centre + bounds.high * sigma;
        let start = self.window.start;
        Proposal {
            window: start + samples.partition_point(|&v| v < low)
                ..start + samples.partition_point(|&v| v <= high),
            centre,
        }
    }

    /// The σ the frames' noise models give the kept samples at `centre`: the root mean square of
    /// each one's model variance there, the photon noise of the signal above the sky included where
    /// the frame states its gain. 0 when the combine gathered no noise.
    ///
    /// The floor under every σ a pass measures: a spread from a few samples can fall far below the
    /// noise the frames carry, and an outlier cannot lower the model.
    pub(super) fn model_sigma(&self, centre: f32) -> f32 {
        let Some(noise) = self.noise else {
            return 0.0;
        };
        let poss = &self.poss[self.window.clone()];
        let variance = poss
            .iter()
            .map(|&pos| noise.variance_at(pos as usize, centre))
            .sum::<f32>()
            / poss.len() as f32;
        variance.sqrt()
    }

    /// The sigma-clip step: a band about the median, in units of each sample's own noise model
    /// there, as IRAF `imcombine reject=ccdclip` does. The samples' variances differ, as a frame's
    /// sky and a warp's confidence do, so one band would be too loose for the precise samples and
    /// too tight for the noisy ones.
    ///
    /// Under [`RejectionScale::Robust`] the unit grows with what the samples scatter beyond their
    /// models: the first pass reads that off the MAD of every sample; a later one by
    /// [`rank_sigma`], because the window it measures is what the earlier passes left, whose tails
    /// they cut: its own MAD, scaled as a complete sample, would shrink at every pass and reject
    /// clean samples at several times the Gaussian tail share.
    pub(super) fn clip_about_median(
        &self,
        bounds: SigmaBounds,
        scale: RejectionScale,
        scratch: &mut MethodScratch,
    ) -> SampleBand {
        let samples = self.samples();
        let poss = &self.poss[self.window.clone()];
        let centre = Spread::median_of_sorted(samples);
        let sigma = |pos: u32| sample_sigma(self.noise.as_ref(), pos, centre);
        let least_sigma = poss
            .iter()
            .map(|&pos| sigma(pos))
            .fold(f32::INFINITY, f32::min);
        let unit = match scale {
            RejectionScale::CcdModel => least_sigma,
            RejectionScale::Robust => {
                let residuals = &mut scratch.column;
                residuals.clear();
                residuals.extend(
                    samples
                        .iter()
                        .zip(poss)
                        .map(|(&value, &pos)| (value - centre) * (least_sigma / sigma(pos))),
                );
                let spread = if self.idx == 0 {
                    for residual in residuals.iter_mut() {
                        *residual = residual.abs();
                    }
                    let mad = statistics::median_of_magnitudes(residuals);
                    statistics::sigma_of_mad(mad, samples.len())
                } else {
                    residuals.sort_unstable_by(f32::total_cmp);
                    let scores = scratch.scores.of_count(self.sorted.len());
                    rank_sigma(residuals, &scores[self.window.clone()])
                };
                spread.max(least_sigma)
            }
        };
        SampleBand {
            centre,
            reach: SigmaBounds {
                low: bounds.low * unit,
                high: bounds.high * unit,
            },
            least_sigma,
            tolerance_floor: self.tolerance_floor,
        }
    }
}
