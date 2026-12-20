//! [`CombineCost`]: what a combine holds, priced once for the plan and the frame cache alike.

use imaginarium::PlanarDesc;

use crate::combine::frame_cache::sample::CombineScratch;
use crate::memory::stage::{Stage, Units};
use crate::stack_product::quality_planes::QualityPlanes;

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
