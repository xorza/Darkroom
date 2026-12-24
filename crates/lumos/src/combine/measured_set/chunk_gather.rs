//! [`ChunkGather`]: the samples of a chunk's pixels, gathered from every frame eight pixels at a
//! time.

use std::array;

use common::USize2;
use glam::USizeVec2;

use crate::combine::frame_read::frame_gate::{FrameGate, GateLanes};
use crate::combine::frame_read::pixel_group::PixelGroup;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::CombineRequest;
use crate::combine::measured_set::row_tallies::RowTallies;
use crate::combine::measured_set::trail_masks::TrailMasks;
use crate::combine::sample_lanes::{LANES, Lanes, NoiseLanes, SampleLanes};
use crate::combine::stored_set::ChunkCtx;
use crate::frame::frame_norm::{FrameNorm, RowNorm};
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::{GainGrid, GainRows};
use crate::noise::ccd_noise::NoiseAt;

/// The flags a combine leaves a sample out for, while enough unflagged samples remain: each says
/// the value is not the photosite's own measurement. Saturation says it is a lower bound of it.
const DOUBTFUL: QualityFlags = QualityFlags::SATURATED
    .union(QualityFlags::DEFECT)
    .union(QualityFlags::COSMIC_RAY)
    .union(QualityFlags::REPAIRED)
    .union(QualityFlags::FLAT_FLOOR);

/// Beside the [`DOUBTFUL`] flags of a sample, that it is not well supported. A bit no flag has.
const POORLY_SUPPORTED: u8 = {
    let bit = 1 << 7;
    assert!(QualityFlags::KNOWN.byte() & bit == 0);
    bit
};

/// Beside the [`DOUBTFUL`] flags of a sample, that it lies on a trail. A bit no flag has.
const ON_TRAIL: u8 = {
    let bit = 1 << 6;
    assert!(QualityFlags::KNOWN.byte() & bit == 0);
    bit
};

/// One chunk of one channel as its row tasks read it: every slice holds one entry a frame.
#[derive(Debug)]
pub(super) struct ChunkGather<'a> {
    pub(super) chunk: ChunkCtx<'a>,
    pub(super) request: CombineRequest<'a>,
    pub(super) gates: &'a [FrameGate<'a>],
    pub(super) flags: &'a [Option<&'a [u8]>],
    /// The node rows of each frame's flat gain the chunk reads, on `gain_grid`, for the noise
    /// model.
    pub(super) gains: &'a [Option<GainRows<'a>>],
    pub(super) gain_grid: GainGrid,
    pub(super) norms: Option<&'a [FrameNorm]>,
    /// The samples to leave out for a trail.
    pub(super) trails: Option<&'a TrailMasks>,
    pub(super) slots: Slots,
    /// The frames' size.
    pub(super) size: USize2,
}

/// The buffers one row is gathered in.
#[derive(Debug, Default)]
pub(super) struct GatherScratch {
    pub(super) samples: SampleLanes,
    /// Each sample's [`DOUBTFUL`] flags, [`POORLY_SUPPORTED`] and [`ON_TRAIL`].
    pub(super) doubts: Vec<[u8; LANES]>,
    /// Each frame's norms along the row, one a slot.
    pub(super) row_norms: Vec<RowNorm>,
}

/// What a gather knows of its pixels beside their samples.
#[derive(Debug, Clone, Copy)]
pub(super) struct Gathered {
    /// The frames that cover each pixel, those left out as doubtful with them.
    pub(super) covered: [usize; LANES],
    /// Whether a saturated sample is among those left to reduce.
    pub(super) bounded: [bool; LANES],
}

impl GatherScratch {
    /// Whether a saturated sample is in the mean of pixel `lane`, `cut` naming by frame those the
    /// reduction cut, a bit a lane. One cut and not named counts as in it.
    pub(super) fn mean_holds_bound(&self, cut: &[u8], lane: usize) -> bool {
        self.bounds(lane)
            .any(|(frame, _)| (cut[frame] >> lane) & 1 == 0)
    }

    /// Whether the median of pixel `lane` was made of a saturated sample: with `below` of its
    /// `count` samples under the least of those, every place in the order up to `count / 2`, which
    /// the middle or both middles lie at, is free of one only where `below` is past it.
    pub(super) fn median_holds_bound(&self, lane: usize) -> bool {
        let least = self
            .bounds(lane)
            .map(|(_, value)| value)
            .fold(f32::INFINITY, f32::min);
        let values = self.samples.values.iter().map(|values| values[lane]);
        let below = values.filter(|&value| value < least).count();
        below <= self.samples.counts[lane] / 2
    }

    /// The saturated samples left of pixel `lane`, each with its frame.
    fn bounds(&self, lane: usize) -> impl Iterator<Item = (usize, f32)> {
        self.samples
            .values
            .iter()
            .zip(&self.doubts)
            .enumerate()
            .filter(move |(_, (values, doubts))| {
                values[lane] < f32::INFINITY && doubts[lane] & QualityFlags::SATURATED.byte() != 0
            })
            .map(move |(frame, (values, _))| (frame, values[lane]))
    }
}

impl ChunkGather<'_> {
    /// Each frame's norms along row `y` of the output, into `scratch`.
    pub(super) fn begin_row(&self, y: usize, scratch: &mut GatherScratch) {
        let Some(norms) = self.norms else {
            return;
        };
        let rows = scratch.row_norms.chunks_exact_mut(self.slots.count());
        for (norm, row_norms) in norms.iter().zip(rows) {
            for (slot, row_norm) in norm.slots.iter().zip(row_norms) {
                *row_norm = slot.row(y, self.size);
            }
        }
    }

    /// The samples of `group`, pixels of row `y` of the output, which [`Self::begin_row`] prepared,
    /// into `scratch`: those [`FrameGate`] admits, less the doubtful, which `tallies`
    /// counts.
    pub(super) fn gather(
        &self,
        y: usize,
        group: &PixelGroup,
        scratch: &mut GatherScratch,
        tallies: &mut RowTallies,
    ) -> Gathered {
        let ChunkCtx {
            frames, channel, ..
        } = self.chunk;
        let CombineRequest { weights, noise, .. } = self.request;
        let GatherScratch {
            samples,
            doubts,
            row_norms,
        } = scratch;
        let slot_count = self.slots.count();
        // One slot for the row, or each pixel's own.
        let slot = self.slots.mosaic().is_none().then_some(channel);
        let slots = group
            .xs()
            .map(|x| self.slots.slot(channel, USizeVec2::new(x, y)));
        let along = group.xs().map(|x| x as f32);
        let gain_points = along.map(|x| self.gain_grid.point(x, y as f32));
        let mut covered = [0u32; LANES];
        let mut doubted = [0u8; LANES];
        for (idx, plane) in frames.iter().enumerate() {
            let mut values = group.read(plane);
            if self.norms.is_some() {
                let norms = &row_norms[idx * slot_count..][..slot_count];
                values = if let Some(slot) = slot {
                    let norm = norms[slot];
                    array::from_fn(|lane| norm.apply(values[lane], along[lane]))
                } else {
                    array::from_fn(|lane| norms[slots[lane]].apply(values[lane], along[lane]))
                };
            }
            // The frame's weight alone: the warp's confidence enters the noise model below, never
            // the mean (`WarpResult`).
            let frame_weights = match (weights, slot) {
                (None, _) => [1.0; LANES],
                (Some(weights), Some(slot)) => [weights.weight(idx, slot); LANES],
                (Some(weights), None) => slots.map(|slot| weights.weight(idx, slot)),
            };
            let GateLanes {
                there,
                confidences,
                well_supported,
            } = self.gates[idx].lanes(group);
            let flags = self.flags[idx].map_or([0; LANES], |plane| group.read(plane));
            let on_trail = self
                .trails
                .map_or([false; LANES], |trails| trails.marked(idx, y, group.xs()));
            for lane in 0..LANES {
                let there = there[lane] && lane < group.count();
                let doubt = flags[lane] & DOUBTFUL.byte()
                    | if well_supported[lane] {
                        0
                    } else {
                        POORLY_SUPPORTED
                    }
                    | if on_trail[lane] { ON_TRAIL } else { 0 };
                debug_assert!(
                    !there || values[lane].is_finite(),
                    "non-finite pixel value entered the combine",
                );
                samples.values[idx][lane] = if there { values[lane] } else { f32::INFINITY };
                samples.weights[idx][lane] = if there { frame_weights[lane] } else { 0.0 };
                doubts[idx][lane] = if there { doubt } else { 0 };
                covered[lane] += u32::from(there);
                doubted[lane] |= doubts[idx][lane];
            }
            if let Some(noise) = noise {
                // Confidence is the warp's inverse variance factor, the flat's gain the factor it
                // multiplied the sample by.
                let models: [NoiseAt; LANES] = match (&self.gains[idx], slot) {
                    (None, Some(slot)) => [noise.model(idx, slot).at(1.0); LANES],
                    (None, None) => slots.map(|slot| noise.model(idx, slot).at(1.0)),
                    (Some(gains), _) => array::from_fn(|lane| {
                        let gain = gains.at(slots[lane], gain_points[lane]);
                        noise.model(idx, slots[lane]).at(gain)
                    }),
                };
                let NoiseLanes { bg, sky, per_unit } = &mut samples.noise;
                for lane in 0..LANES {
                    let there = there[lane] && lane < group.count();
                    let model = models[lane].over(if there { confidences[lane] } else { 1.0 });
                    bg[idx][lane] = model.bg;
                    sky[idx][lane] = model.sky;
                    per_unit[idx][lane] = model.per_unit;
                }
            }
        }
        let covered = covered.map(|count| count as usize);
        samples.counts = covered;
        let mut bounded = [false; LANES];
        for lane in (0..LANES).filter(|&lane| doubted[lane] != 0) {
            bounded[lane] =
                leave_out_doubtful(samples, doubts, lane, self.request.min_survivors, tallies);
        }
        Gathered { covered, bounded }
    }
}

/// Leave out the doubtful samples of pixel `lane`, those with a flag [`DOUBTFUL`] names, those
/// not well supported and those on a trail, when at least `min_survivors` others remain; otherwise keep every sample.
/// Counts each flagged sample in `tallies` as left out or as kept, and returns whether a saturated
/// one is kept.
///
/// A well supported sample whose only such flag is saturation is a lower bound. Above the weighted
/// mean of the clean ones it stays: they are the samples that happened to read low, and the mean of
/// them alone is further from the signal than the bound is. At or below that mean it says nothing
/// and leaves.
fn leave_out_doubtful(
    samples: &mut SampleLanes,
    doubts: &[[u8; LANES]],
    lane: usize,
    min_survivors: usize,
    tallies: &mut RowTallies,
) -> bool {
    let count = samples.counts[lane];
    let there = |values: &Lanes| values[lane] < f32::INFINITY;
    let mut clean = 0;
    let mut weight = 0.0f64;
    let mut weighted = 0.0f64;
    for ((values, weights), doubt) in samples.values.iter().zip(&samples.weights).zip(doubts) {
        if there(values) && doubt[lane] == 0 {
            clean += 1;
            let sample_weight = f64::from(weights[lane]);
            weight += sample_weight;
            weighted += sample_weight * f64::from(values[lane]);
        }
    }
    debug_assert!(clean < count, "a doubted pixel has a doubtful sample");
    let saturation = QualityFlags::SATURATED.byte();
    let flags = |doubt: u8| QualityFlags::from_byte(doubt & QualityFlags::KNOWN.byte());
    let mut saturated = false;
    let clean_mean = weighted / weight;
    for ((values, weights), doubt) in samples
        .values
        .iter_mut()
        .zip(&mut samples.weights)
        .zip(doubts)
    {
        let doubt = doubt[lane];
        if doubt == 0 {
            continue;
        }
        let stays =
            clean < min_survivors || (doubt == saturation && f64::from(values[lane]) > clean_mean);
        if stays {
            tallies.kept.tally(flags(doubt));
            saturated |= doubt & saturation != 0;
        } else {
            tallies.excluded.tally(flags(doubt));
            tallies.trail_samples += u64::from(doubt & ON_TRAIL != 0);
            values[lane] = f32::INFINITY;
            weights[lane] = 0.0;
            samples.counts[lane] -= 1;
        }
    }
    saturated
}
