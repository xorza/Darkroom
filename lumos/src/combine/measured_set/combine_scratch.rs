//! [`CombineScratch`]: the buffers a combine's jobs work in.

use crate::combine::measured_set::chunk_gather::GatherScratch;
use crate::combine::reducer::lane_reducer::ReducerScratch;
use crate::combine::reducer::sample_lanes::{LANES, SampleLanes};
use crate::frame::frame_norm::RowNorm;
use crate::scratch_pool::{self, Scratch};

/// Everything one combine job needs beyond the pixels, for eight of them at a time.
///
/// Leased from a [`ScratchPool`](crate::scratch_pool::ScratchPool) shaped by the frame count. The
/// buffers are indexed directly, so they hold the frame count as their length.
#[derive(Debug, Default)]
pub(crate) struct CombineScratch {
    pub(super) gather: GatherScratch,
    pub(super) reducer: ReducerScratch,
}

/// The slots a frame has at most: a channel or a color of a mosaic each.
const MAX_SLOTS: usize = 3;

impl CombineScratch {
    /// The bytes one scratch holds at most for `frame_count` frames: eight samples with their
    /// doubts and a row's norms a frame, and the reducer's buffers.
    pub(crate) const fn heap_bytes(frame_count: usize) -> usize {
        frame_count
            .saturating_mul(size_of::<[u8; LANES]>() + MAX_SLOTS * size_of::<RowNorm>())
            .saturating_add(SampleLanes::heap_bytes(frame_count))
            .saturating_add(ReducerScratch::heap_bytes(frame_count))
    }
}

impl Scratch for CombineScratch {
    /// The frame count.
    type Shape = usize;

    fn build(frame_count: usize) -> Self {
        let mut scratch = Self::default();
        scratch.fit(frame_count);
        scratch
    }

    fn fit(&mut self, frame_count: usize) {
        let GatherScratch {
            samples,
            doubts,
            row_norms,
        } = &mut self.gather;
        samples.fit(frame_count);
        scratch_pool::fit_column(doubts, frame_count);
        scratch_pool::fit_column(row_norms, MAX_SLOTS * frame_count);
        self.reducer.fit(frame_count);
    }

    fn has_shape(&self, frame_count: usize) -> bool {
        self.gather.samples.frame_count() == frame_count
            && self.gather.doubts.len() == frame_count
            && self.gather.row_norms.len() == MAX_SLOTS * frame_count
    }
}
