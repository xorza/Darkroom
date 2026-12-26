//! [`PlannedCombine`]: a combine as a memory plan prices it, before its frames exist, and
//! [`CombineCost`], the one price the plan and the combine itself read.

use imaginarium::PlanarDesc;

use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::band_medians::BandMedians;
use crate::combine::measured_set::combine_scratch::CombineScratch;
use crate::combine::measured_set::trail_masks::TrailMasks;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::planned_pair::PlannedPair;
use crate::frame_store::stored_layout::StoredLayout;
use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
use crate::stack_product::quality_planes::QualityPlanes;

/// The settings a combine is priced by: its normalization, its output planes, whether its rejection
/// reads the image around a pixel, and whether the trails it cuts grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlannedCombine {
    pub(crate) normalization: Normalization,
    pub(crate) quality: QualityPlanes,
    pub(crate) structure: bool,
    pub(crate) trails: bool,
}

/// The frames a planned combine reads: `count` frames of `desc` stored in `layout`, read in
/// `slots`, on `workers`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlannedFrames {
    pub(crate) count: usize,
    pub(crate) desc: PlanarDesc,
    pub(crate) layout: StoredLayout,
    pub(crate) slots: Slots,
    pub(crate) workers: usize,
}

impl PlannedCombine {
    /// The normalization and the combine of `frames`, each kept at `kept`.
    pub(crate) fn stages(self, frames: PlannedFrames, kept: usize) -> [MemoryStage; 2] {
        [
            MemoryStage {
                kept_bytes: kept,
                held_bytes: frames.workers.min(frames.count) * self.pair_bytes(&frames),
                in_flight_bytes: 0,
                units: Units::Whole,
                set: FrameSet::Read,
            },
            self.combine_stage(&frames, kept),
        ]
    }

    /// The most bytes one frame of `frames` is fitted to the reference in.
    pub(crate) fn pair_bytes(self, frames: &PlannedFrames) -> usize {
        PlannedPair {
            desc: frames.desc,
            slots: frames.slots,
            normalization: self.normalization,
        }
        .heap_bytes()
    }

    /// The combine of `frames`, each kept at `kept`: the [`CombineCost`] of the coverage planes,
    /// the flag plane and every frame in its layout, an upper bound for frames that carry no
    /// quality planes or flags.
    pub(crate) fn combine_stage(self, frames: &PlannedFrames, kept: usize) -> MemoryStage {
        let &PlannedFrames {
            count,
            desc,
            layout,
            workers,
            ..
        } = frames;
        CombineCost {
            desc,
            quality: self.quality,
            coverage_planes: usize::from(self.quality.coverage),
            flag_planes: 1,
            frame_pixel_bytes: count * layout.pixel_bytes(),
            frame_count: count,
            structure: self.structure,
            trails: self.trails,
            workers,
        }
        .stage(kept)
    }
}

/// The chunk copies a spilled combine holds at once: the one it reduces and the next, read ahead.
const CHUNK_COPIES: usize = 2;

/// The bytes a spilled combine copies for a row of `width` pixels of frames of `pixel_bytes` a
/// pixel in all.
pub(crate) const fn copied_row_bytes(pixel_bytes: usize, width: usize) -> usize {
    CHUNK_COPIES * pixel_bytes * width
}

/// What a combine of `desc` holds: the output planes `quality` asks for, its `coverage_planes`
/// and `flag_planes`, and a [`CombineScratch`] for `frame_count` frames on each of its `workers`;
/// of a set not whole in memory also the [`copied_row_bytes`] of every frame per output row,
/// `frame_pixel_bytes` a pixel over all frames. A clip that knows the image's `structure` holds
/// [`BandMedians`], and a row more above and below each copy; one whose `trails` grow holds
/// [`TrailMasks`]. A resident combine reads its frames where they
/// lie, which [`Units::Rows`] charges nothing for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CombineCost {
    pub(crate) desc: PlanarDesc,
    pub(crate) quality: QualityPlanes,
    pub(crate) coverage_planes: usize,
    pub(crate) flag_planes: usize,
    pub(crate) frame_pixel_bytes: usize,
    pub(crate) frame_count: usize,
    pub(crate) structure: bool,
    pub(crate) trails: bool,
    pub(crate) workers: usize,
}

impl CombineCost {
    pub(crate) const fn stage(self, kept: usize) -> MemoryStage {
        let Self {
            desc,
            quality,
            coverage_planes,
            flag_planes,
            frame_pixel_bytes,
            frame_count,
            structure,
            trails,
            workers,
        } = self;
        let row_bytes = copied_row_bytes(frame_pixel_bytes, desc.width());
        let around_bytes = if structure {
            BandMedians::heap_bytes(desc, workers) + 2 * row_bytes
        } else {
            0
        };
        let trail_bytes = if trails {
            TrailMasks::heap_bytes(desc.size(), frame_count)
        } else {
            0
        };
        MemoryStage {
            kept_bytes: kept,
            held_bytes: quality.pixel_bytes(desc.channel_count(), coverage_planes, flag_planes)
                * desc.pixel_count()
                + workers.saturating_mul(CombineScratch::heap_bytes(frame_count))
                + around_bytes
                + trail_bytes,
            in_flight_bytes: row_bytes,
            units: Units::Rows(desc.height()),
            set: FrameSet::Read,
        }
    }
}
