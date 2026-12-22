//! [`PlannedCombine`]: a combine as a memory plan prices it, before its frames exist, and
//! [`CombineCost`], the one price the plan and the combine itself read.

use imaginarium::PlanarDesc;

use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::sample::CombineScratch;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::planned_normalization::{PlannedNormalization, SetCoverage};
use crate::frame_store::stored_layout::StoredLayout;
use crate::memory::stage::{Stage, Units};
use crate::stack_product::quality_planes::QualityPlanes;

/// The settings a combine is priced by: its normalization and its output planes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlannedCombine {
    pub(crate) normalization: Normalization,
    pub(crate) quality: QualityPlanes,
}

/// The frames a planned combine reads: `count` frames of `desc` stored in `layout`, read in
/// `slots`, covering the pixels as `coverage` says, on `workers`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlannedFrames {
    pub(crate) count: usize,
    pub(crate) desc: PlanarDesc,
    pub(crate) layout: StoredLayout,
    pub(crate) slots: Slots,
    pub(crate) coverage: SetCoverage,
    pub(crate) workers: usize,
}

impl PlannedCombine {
    /// The normalization and the combine of `frames`, each kept at `kept`. The combine is the
    /// [`CombineCost`] of a coverage plane (one per channel when channels have their own rule), the
    /// flag plane and every frame in its layout: an upper bound for frames that carry no quality
    /// planes or flags.
    pub(crate) fn stages(self, frames: PlannedFrames, kept: usize) -> [Stage; 2] {
        let PlannedFrames {
            count,
            desc,
            layout,
            slots,
            coverage,
            workers,
        } = frames;
        let coverage_planes = usize::from(self.quality.coverage)
            * match coverage {
                SetCoverage::Common => 1,
                SetCoverage::PerChannel => desc.channel_count(),
            };
        [
            Stage {
                kept_bytes: kept,
                held_bytes: PlannedNormalization {
                    frame_count: count,
                    desc,
                    slots,
                    normalization: self.normalization,
                    coverage,
                    threads: workers,
                }
                .heap_bytes(),
                in_flight_bytes: 0,
                units: Units::Whole,
            },
            CombineCost {
                desc,
                quality: self.quality,
                coverage_planes,
                flag_planes: 1,
                frame_pixel_bytes: count * layout.pixel_bytes(),
                frame_count: count,
                workers,
            }
            .stage(kept),
        ]
    }
}

/// The chunk copies a spilled combine holds at once: the one it reduces and the next, read ahead.
const CHUNK_COPIES: usize = 2;

/// What a combine of `desc` holds: the output planes `quality` asks for, its `coverage_planes`
/// and `flag_planes`, and a [`CombineScratch`] for `frame_count` frames on each of its `workers`;
/// on the spill tier also [`CHUNK_COPIES`] copies of every frame's row per output row,
/// `frame_pixel_bytes` a pixel over all frames. A resident combine reads its frames where they
/// lie, which [`Units::Rows`] charges nothing for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CombineCost {
    pub(crate) desc: PlanarDesc,
    pub(crate) quality: QualityPlanes,
    pub(crate) coverage_planes: usize,
    pub(crate) flag_planes: usize,
    pub(crate) frame_pixel_bytes: usize,
    pub(crate) frame_count: usize,
    pub(crate) workers: usize,
}

impl CombineCost {
    pub(crate) const fn stage(self, kept: usize) -> Stage {
        let Self {
            desc,
            quality,
            coverage_planes,
            flag_planes,
            frame_pixel_bytes,
            frame_count,
            workers,
        } = self;
        Stage {
            kept_bytes: kept,
            held_bytes: quality.pixel_bytes(desc.channel_count(), coverage_planes, flag_planes)
                * desc.pixel_count()
                + workers.saturating_mul(CombineScratch::heap_bytes(frame_count)),
            in_flight_bytes: CHUNK_COPIES * frame_pixel_bytes * desc.width(),
            units: Units::Rows(desc.height()),
        }
    }
}
