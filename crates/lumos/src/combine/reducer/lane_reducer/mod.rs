//! [`LaneReducer`]: what a [`Combine`] reduces each pixel's samples to, eight pixels at once.

use std::array;

use crate::combine::reducer::combined_sample::CombinedSample;
use crate::combine::reducer::lane_means;
use crate::combine::reducer::rejected_mean::{RejectedMean, RejectedMeanReducer};
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::batch::sort_network::MedianNetwork;
use crate::combine::rejection::batch::{
    BatchClip, ClipScratch, ClipStart, Clipped, Screened, Settled,
};
use crate::combine::rejection::scratch_buffers::ScratchBuffers;
use crate::combine::sample_lanes::{LANES, Lanes, PixelColumn, SampleLanes};
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::small_n::Fallback;
use crate::scratch_pool;

/// A [`Combine`] over a set of frames, its constants and networks made once.
#[derive(Debug, Clone)]
pub(crate) struct LaneReducer {
    reduction: Reduction,
    quality: SampleQuality,
    /// Whether [`ReducerScratch::cut_high`] is wanted of every pixel, for the trails to grow from.
    marks_cuts: bool,
}

#[derive(Debug, Clone)]
enum Reduction {
    Median(MedianNetwork),
    Mean,
    /// A sigma clip, whose band may widen by what a pixel's neighbours show.
    Clipped {
        mean: RejectedMeanReducer,
        clip: BatchClip,
    },
    /// The other rejections, a pixel at a time.
    Rejected(RejectedMeanReducer),
}

/// The buffers a [`LaneReducer`] works in.
#[derive(Debug, Default)]
pub(crate) struct ReducerScratch {
    column: PixelColumn,
    clip: ClipScratch,
    pub(crate) buffers: ScratchBuffers,
    /// By frame, the pixels whose sample of it the last call cut above the band, a bit a lane: of
    /// every pixel when the combine's trails grow, else of those the call named as bounded.
    pub(crate) cut_high: Vec<u8>,
}

/// Eight pixels as one look at their own samples leaves them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FirstPass {
    /// Each pixel's sample; nothing yet of one that `screened` cuts of.
    pub(crate) samples: [CombinedSample; LANES],
    /// Under a sigma clip, what its first pass showed.
    pub(crate) screened: Option<Screened>,
}

/// How a rejected mean treats each pixel, by the samples it has.
#[derive(Debug, Clone, Copy)]
struct Routes {
    /// Whether the clip tests it: the others keep every sample.
    tested: [bool; LANES],
    /// The fewest samples the clip leaves it.
    fewest: [usize; LANES],
    /// Whether the small-sample fallback combines it.
    falls_back: [bool; LANES],
}

impl ReducerScratch {
    /// The bytes [`Self::fit`] holds for `frame_count` frames.
    pub(crate) const fn heap_bytes(frame_count: usize) -> usize {
        PixelColumn::heap_bytes(frame_count)
            .saturating_add(ClipScratch::heap_bytes(frame_count))
            .saturating_add(ScratchBuffers::heap_bytes(frame_count))
            .saturating_add(frame_count)
    }

    pub(crate) fn fit(&mut self, frame_count: usize) {
        let Self {
            column,
            clip,
            buffers,
            cut_high,
        } = self;
        column.reserve(frame_count);
        clip.fit(frame_count);
        buffers.reserve(frame_count);
        scratch_pool::fit_column(cut_high, frame_count);
    }
}

impl LaneReducer {
    /// `combine` over sets of `frame_count` frames, one at least.
    pub(crate) fn new(
        combine: Combine,
        quality: SampleQuality,
        min_survivors: usize,
        frame_count: usize,
    ) -> Self {
        let reduction = match combine {
            Combine::Median => Reduction::Median(MedianNetwork::of_count(frame_count)),
            Combine::Mean => Reduction::Mean,
            Combine::RejectedMean {
                rejection, small_n, ..
            } => {
                let mean = RejectedMean {
                    rejection,
                    small_n,
                    min_survivors,
                    quality,
                }
                .reducer();
                match rejection {
                    Rejection::SigmaClip(config) => Reduction::Clipped {
                        mean,
                        clip: BatchClip::new(config, frame_count),
                    },
                    Rejection::Winsorized(_) | Rejection::Trim(_) | Rejection::Gesd(_) => {
                        Reduction::Rejected(mean)
                    }
                }
            }
        };
        Self {
            reduction,
            quality,
            marks_cuts: combine.trails().is_some(),
        }
    }

    /// Reduce each pixel of `samples` that its own samples settle: all of them, but under a sigma
    /// clip those its first pass cuts of, which [`Self::settle`] takes. `bounded` are the pixels a
    /// saturated sample is among.
    pub(crate) fn first(
        &self,
        samples: &SampleLanes,
        bounded: [bool; LANES],
        scratch: &mut ReducerScratch,
    ) -> FirstPass {
        scratch.cut_high.fill(0);
        let done = |samples| FirstPass {
            samples,
            screened: None,
        };
        match &self.reduction {
            Reduction::Median(network) => {
                let work = &mut scratch.clip.kept;
                let medians = network.medians(&samples.values, samples.counts, work);
                let weights = lane_means::weight_sums(samples);
                done(array::from_fn(|lane| {
                    if samples.counts[lane] == 0 {
                        CombinedSample::uncovered()
                    } else {
                        CombinedSample::of_median(medians[lane], weights[lane], self.quality)
                    }
                }))
            }
            Reduction::Mean => done(lane_means::of_kept(
                samples,
                &samples.values,
                samples.counts,
                self.quality,
            )),
            Reduction::Rejected(mean) => {
                let mut reduced = [CombinedSample::uncovered(); LANES];
                for (lane, reduced) in reduced.iter_mut().enumerate() {
                    if samples.counts[lane] > 0 {
                        *reduced = Self::reduce_lane(mean, samples, lane, 0.0, scratch);
                        if self.marks_cuts || bounded[lane] {
                            Self::mark_rejected(samples, lane, *reduced, scratch);
                        }
                    }
                }
                done(reduced)
            }
            Reduction::Clipped { mean, clip } => {
                let routes = Routes::of(&mean.mean, samples.counts);
                let screened = clip.screen(
                    samples,
                    routes.tested,
                    &mut scratch.clip,
                    &mut scratch.buffers.methods.scores,
                );
                let mut reduced =
                    lane_means::of_kept(samples, &samples.values, samples.counts, self.quality);
                for (lane, reduced) in reduced.iter_mut().enumerate() {
                    if routes.falls_back[lane] {
                        *reduced = Self::reduce_lane(mean, samples, lane, 0.0, scratch);
                    } else if routes.tested[lane] {
                        *reduced = mean.corrected(*reduced);
                    }
                }
                FirstPass {
                    samples: reduced,
                    screened: Some(screened),
                }
            }
        }
    }

    /// Clip and average the pixels of `samples` that `start` names; nothing of the others.
    pub(crate) fn settle(
        &self,
        samples: &SampleLanes,
        start: &ClipStart,
        bounded: [bool; LANES],
        scratch: &mut ReducerScratch,
    ) -> [CombinedSample; LANES] {
        let Reduction::Clipped { mean, clip } = &self.reduction else {
            unreachable!("only a sigma clip leaves a pixel unsettled");
        };
        scratch.cut_high.fill(0);
        let routes = Routes::of(&mean.mean, samples.counts);
        debug_assert!((0..LANES).all(|lane| routes.tested[lane] || !start.waits[lane]));
        let Settled {
            clipped,
            tolerance_floors,
        } = clip.clip(
            samples,
            start,
            routes.fewest,
            &mut scratch.clip,
            &mut scratch.buffers.methods.scores,
        );
        let marked: [bool; LANES] =
            array::from_fn(|lane| start.waits[lane] && (self.marks_cuts || bounded[lane]));
        let clip_marked =
            array::from_fn(|lane| marked[lane] && matches!(clipped[lane], Clipped::Kept(_)));
        if clip_marked != [false; LANES] {
            Self::mark_cuts(
                samples,
                &scratch.clip.kept,
                clip_marked,
                &mut scratch.cut_high,
            );
        }
        let mut counts = samples.counts;
        for (count, clipped) in counts.iter_mut().zip(clipped) {
            if let Clipped::Kept(cut) = clipped {
                *count -= cut.low + cut.high;
            }
        }
        let mut reduced = lane_means::of_kept(samples, &scratch.clip.kept, counts, self.quality);
        for lane in (0..LANES).filter(|&lane| start.waits[lane]) {
            reduced[lane] = match clipped[lane] {
                Clipped::Kept(rejected) => CombinedSample {
                    rejected,
                    ..mean.corrected(reduced[lane])
                },
                Clipped::TooFew => {
                    let reduced =
                        Self::reduce_lane(mean, samples, lane, tolerance_floors[lane], scratch);
                    if marked[lane] {
                        Self::mark_rejected(samples, lane, reduced, scratch);
                    }
                    reduced
                }
            };
        }
        reduced
    }

    /// Whether a pixel of `count` samples reduces to their median.
    pub(crate) const fn takes_median(&self, count: usize) -> bool {
        match &self.reduction {
            Reduction::Median(_) => true,
            Reduction::Mean => false,
            Reduction::Clipped { mean, .. } | Reduction::Rejected(mean) => {
                match mean.mean.small_n {
                    Some(small_n) => {
                        small_n.falls_back(count) && matches!(small_n.fallback, Fallback::Median)
                    }
                    None => false,
                }
            }
        }
    }

    fn reduce_lane(
        mean: &RejectedMeanReducer,
        samples: &SampleLanes,
        lane: usize,
        tolerance_floor: f32,
        scratch: &mut ReducerScratch,
    ) -> CombinedSample {
        let ReducerScratch {
            column, buffers, ..
        } = scratch;
        mean.reduce(samples.pixel(lane, column), tolerance_floor, buffers)
    }

    /// Set in `cut_high` the samples of pixel `lane` that [`Self::reduce_lane`], whose sorted
    /// samples `scratch` still holds, cut above the band to `reduced`.
    fn mark_rejected(
        samples: &SampleLanes,
        lane: usize,
        reduced: CombinedSample,
        scratch: &mut ReducerScratch,
    ) {
        let high = reduced.rejected.high;
        if high > 0 {
            let kept = samples.counts[lane] - high;
            for &pos in &scratch.buffers.sorted.poss()[kept..] {
                scratch.cut_high[samples.frame_at(lane, pos as usize)] |= 1 << lane;
            }
        }
    }

    /// Set in `cut_high` the samples of the pixels `lanes` names that `kept` no longer holds, cut
    /// above the band.
    fn mark_cuts(samples: &SampleLanes, kept: &[Lanes], lanes: [bool; LANES], cut_high: &mut [u8]) {
        for ((cut_high, values), kept) in cut_high.iter_mut().zip(&samples.values).zip(kept) {
            for lane in (0..LANES).filter(|&lane| lanes[lane]) {
                let cut = kept[lane] == f32::INFINITY && values[lane] < f32::INFINITY;
                *cut_high |= u8::from(cut) << lane;
            }
        }
    }
}

impl Routes {
    fn of(mean: &RejectedMean, counts: [usize; LANES]) -> Self {
        let falls_back = counts.map(|count| {
            count > 0
                && mean
                    .small_n
                    .is_some_and(|small_n| small_n.falls_back(count))
        });
        let fewest = counts.map(|count| mean.rejection.survivor_floor(count, mean.min_survivors));
        Self {
            tested: array::from_fn(|lane| !falls_back[lane] && counts[lane] > fewest[lane]),
            fewest,
            falls_back,
        }
    }
}

#[cfg(test)]
mod tests;
