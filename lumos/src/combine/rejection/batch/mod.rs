//! [`BatchClip`]: a sigma clip of eight pixels at once.
//!
//! [`Rejection::surviving_window`](crate::combine::rejection::Rejection) is its reference: a pixel
//! keeps the same samples whichever clips it. A pixel a pass would leave fewer than its fewest
//! survivors goes there, as that rule ranks the pixel's samples.

mod simd;
pub(crate) mod sort_network;

use std::array;

use ::simd::Kernel;

use crate::combine::reducer::sample_lanes::{LANES, Lanes, SampleLanes};
use crate::combine::rejection::batch::simd::{
    Band, Cut, CutCounts, NoiseSummary, Residual, Sort, Standardize,
};
use crate::combine::rejection::batch::sort_network::{MedianNetwork, SortNetwork};
use crate::combine::rejection::end_counts::EndCounts;
use crate::combine::rejection::normal_scores::NormalScores;
use crate::combine::rejection::pass;
use crate::combine::rejection::rejection_scale::RejectionScale;
use crate::combine::rejection::sigma_clip_config::SigmaClipConfig;
use crate::math::statistics;
use crate::math::statistics::spread::Spread;
use crate::scratch_pool;

/// What noise alone gives the range of nine medians, in the σ of one: nine Gaussian values span 2.97
/// of theirs on average, and more than this in one set of 20 (Harter, *Annals of Mathematical
/// Statistics* 31, 1960). An allowance of the average would widen the band at half of a flat sky's
/// pixels.
const NOISE_RANGE: f32 = 4.39;

/// The σ of a median of many Gaussian samples over their mean's, `√(π/2)`.
const MEDIAN_SIGMA: f32 = 1.253_314_1;

/// A sigma clip over the samples of a set of frames, its networks made once.
#[derive(Debug, Clone)]
pub(crate) struct BatchClip {
    config: SigmaClipConfig,
    median: MedianNetwork,
    /// For the passes after the first, which rank what they keep.
    sort: SortNetwork,
}

/// The columns a clip works in, one slot a frame.
#[derive(Debug, Default)]
pub(crate) struct ClipScratch {
    /// The samples, each finite while its pixel keeps it: as [`simd`] says.
    pub(crate) kept: Vec<Lanes>,
    ratios: Vec<Lanes>,
    work: Vec<Lanes>,
    residuals: Vec<Lanes>,
    /// One pixel's ranked residuals.
    ranked: Vec<f32>,
}

/// The first pass's band about each pixel's samples, with no tolerance beyond their noise.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Screened {
    /// The median of its samples, NaN with none.
    pub(crate) medians: Lanes,
    /// The σ the least noisy of its samples is held to.
    pub(crate) units: Lanes,
    /// Whether the band cuts any of them.
    pub(crate) cuts: [bool; LANES],
}

/// Where a clip starts: what [`BatchClip::screen`] showed of each pixel, and the range of the
/// medians around it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClipStart {
    pub(crate) medians: Lanes,
    pub(crate) units: Lanes,
    /// The pixels to clip.
    pub(crate) waits: [bool; LANES],
    pub(crate) ranges: Lanes,
}

/// What a clip left, and the tolerance it gave each pixel.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Settled {
    pub(crate) clipped: [Clipped; LANES],
    pub(crate) tolerance_floors: Lanes,
}

/// What a clip left of each pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clipped {
    /// The samples still in [`ClipScratch::kept`].
    Kept(EndCounts),
    /// A pass would have left too few: the scalar clip decides.
    TooFew,
}

/// How far a clip has come with each pixel.
#[derive(Debug, Clone, Copy)]
struct Progress {
    /// The samples the pixel had.
    counts: [usize; LANES],
    cut: [EndCounts; LANES],
    /// Whether the next pass tests it.
    testing: [bool; LANES],
}

/// What a pass reads its band off: the samples' median, and the σ the least noisy is held to.
#[derive(Debug, Clone, Copy)]
struct Measured {
    centres: Lanes,
    units: Lanes,
}

impl ClipScratch {
    /// The bytes [`Self::fit`] holds for `frame_count` frames.
    pub(crate) const fn heap_bytes(frame_count: usize) -> usize {
        frame_count.saturating_mul(4 * size_of::<Lanes>() + size_of::<f32>())
    }

    pub(crate) fn fit(&mut self, frame_count: usize) {
        let Self {
            kept,
            ratios,
            work,
            residuals,
            ranked,
        } = self;
        for column in [kept, ratios, work, residuals] {
            scratch_pool::fit_column(column, frame_count);
        }
        ranked.clear();
        ranked.reserve_exact(frame_count);
    }
}

impl BatchClip {
    /// `config` over sets of `frame_count` frames, one at least.
    pub(crate) fn new(config: SigmaClipConfig, frame_count: usize) -> Self {
        Self {
            config,
            median: MedianNetwork::of_count(frame_count),
            sort: SortNetwork::of_count(frame_count),
        }
    }

    /// The first pass over the `tested` pixels, with no tolerance beyond the noise. A pixel it cuts
    /// nothing of is settled, whatever tolerance would widen its band.
    pub(crate) fn screen(
        &self,
        samples: &SampleLanes,
        tested: [bool; LANES],
        scratch: &mut ClipScratch,
        scores: &mut NormalScores,
    ) -> Screened {
        scratch.kept.copy_from_slice(&samples.values);
        let progress = Progress {
            counts: samples.counts,
            cut: [EndCounts::NONE; LANES],
            testing: tested,
        };
        let Measured { centres, units } = self.measure(0, samples, &progress, scratch, scores);
        let cut = self.cut(tested, centres, units, [0.0; LANES], scratch);
        Screened {
            medians: centres,
            units,
            cuts: array::from_fn(|lane| cut.of(lane) != EndCounts::NONE),
        }
    }

    /// Every pass over the pixels `start` names, no pixel left with fewer than its `fewest`. Each
    /// band is wider by the structure's share of what the medians around the pixel range over
    /// beyond their noise.
    pub(crate) fn clip(
        &self,
        samples: &SampleLanes,
        start: &ClipStart,
        fewest: [usize; LANES],
        scratch: &mut ClipScratch,
        scores: &mut NormalScores,
    ) -> Settled {
        scratch.kept.copy_from_slice(&samples.values);
        let mut progress = Progress {
            counts: samples.counts,
            cut: [EndCounts::NONE; LANES],
            testing: start.waits,
        };
        let noise = Self::standardize(samples, start.medians, Residual::Signed, scratch);
        let tolerance_floors = array::from_fn(|lane| {
            if start.waits[lane] {
                self.tolerance_floor(
                    start.ranges[lane],
                    noise.variance_sum[lane],
                    samples.counts[lane],
                )
            } else {
                0.0
            }
        });
        let mut measured = Measured {
            centres: start.medians,
            units: start.units,
        };
        let mut too_few = [false; LANES];
        for idx in 1..=self.config.max_iterations as usize {
            let Measured { centres, units } = measured;
            let counts = self.cut(progress.testing, centres, units, tolerance_floors, scratch);
            for lane in 0..LANES {
                let cut = counts.of(lane);
                progress.testing[lane] &= cut != EndCounts::NONE;
                progress.cut[lane] = progress.cut[lane].merged(cut);
                let left = progress.left(lane);
                too_few[lane] |= progress.testing[lane] && left < fewest[lane];
                progress.testing[lane] &= left > fewest[lane];
            }
            if progress.testing == [false; LANES] || idx == self.config.max_iterations as usize {
                break;
            }
            measured = self.measure(idx, samples, &progress, scratch, scores);
        }
        Settled {
            clipped: array::from_fn(|lane| {
                if too_few[lane] {
                    Clipped::TooFew
                } else {
                    Clipped::Kept(progress.cut[lane])
                }
            }),
            tolerance_floors,
        }
    }

    /// How far past its band a sample of a pixel may lie, whose `count` samples' variances sum to
    /// `variance_sum` and around which the medians range over `range`.
    pub(crate) fn tolerance_floor(&self, range: f32, variance_sum: f32, count: usize) -> f32 {
        let mean_sigma = variance_sum.sqrt() / count as f32;
        self.config.structure * (range - NOISE_RANGE * MEDIAN_SIGMA * mean_sigma).max(0.0)
    }

    /// The band of pass `idx` over `progress`'s tested pixels, by what `scratch` keeps, as
    /// [`Pass::clip_about_median`](crate::combine::rejection::pass::Pass::clip_about_median).
    fn measure(
        &self,
        idx: usize,
        samples: &SampleLanes,
        progress: &Progress,
        scratch: &mut ClipScratch,
        scores: &mut NormalScores,
    ) -> Measured {
        let left = array::from_fn(|lane| progress.left(lane));
        let centres = self.median.medians(&scratch.kept, left, &mut scratch.work);
        let residual = if idx == 0 {
            Residual::Magnitude
        } else {
            Residual::Signed
        };
        let mut units = Self::standardize(samples, centres, residual, scratch).least_sigma;
        let ClipScratch {
            work,
            residuals,
            ranked,
            ..
        } = scratch;
        match self.config.scale {
            RejectionScale::CcdModel => {}
            RejectionScale::Robust if idx == 0 => {
                let mads = self.median.medians(residuals, left, work);
                for lane in (0..LANES).filter(|&lane| progress.testing[lane]) {
                    units[lane] = statistics::sigma_of_mad(mads[lane], left[lane]).max(units[lane]);
                }
            }
            RejectionScale::Robust => {
                Sort {
                    columns: residuals,
                    network: &self.sort,
                }
                .dispatch();
                for lane in (0..LANES).filter(|&lane| progress.testing[lane]) {
                    let EndCounts { low, .. } = progress.cut[lane];
                    let window = low..low + left[lane];
                    ranked.clear();
                    ranked.extend(residuals[window.clone()].iter().map(|row| row[lane]));
                    let scores = scores.of_count(progress.counts[lane]);
                    units[lane] = pass::rank_sigma(ranked, &scores[window]).max(units[lane]);
                }
            }
        }
        Measured { centres, units }
    }

    fn standardize(
        samples: &SampleLanes,
        centres: Lanes,
        residual: Residual,
        scratch: &mut ClipScratch,
    ) -> NoiseSummary {
        Standardize {
            values: &scratch.kept,
            noise: &samples.noise,
            centre: centres,
            resolution: centres.map(Spread::resolution),
            residual,
            ratios: &mut scratch.ratios,
            residuals: &mut scratch.residuals,
        }
        .dispatch()
    }

    /// Cut from what `scratch` keeps of the pixels `testing` names the samples outside their bands,
    /// whose deviations it holds the ratios of.
    fn cut(
        &self,
        testing: [bool; LANES],
        centres: Lanes,
        units: Lanes,
        tolerance_floors: Lanes,
        scratch: &mut ClipScratch,
    ) -> CutCounts {
        let mut band = Band::OPEN;
        for lane in (0..LANES).filter(|&lane| testing[lane]) {
            band.close(
                lane,
                centres[lane],
                self.config.sigma,
                units[lane],
                tolerance_floors[lane],
            );
        }
        Cut {
            values: &mut scratch.kept,
            ratios: &scratch.ratios,
            band,
        }
        .dispatch()
    }
}

impl Progress {
    const fn left(&self, lane: usize) -> usize {
        let EndCounts { low, high } = self.cut[lane];
        self.counts[lane] - low - high
    }
}

#[cfg(test)]
mod tests;
