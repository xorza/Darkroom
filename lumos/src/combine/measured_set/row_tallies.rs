//! [`RowTallies`]: what a combine counts as it reduces.

use crate::combine::reducer::combined_sample::CombinedSample;
use crate::combine::rejection::end_counts::EndCounts;
use crate::image::flags::flag_counts::FlagCounts;

/// What a combine counts for its [`RunReport`](crate::RunReport): the flagged samples it left out,
/// those it kept, those the rejection took from either end, those left out for a trail, and the pixels
/// the small-sample fallback took. Each row task counts its own and the rows fold together.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct RowTallies {
    pub(super) excluded: FlagCounts,
    pub(super) kept: FlagCounts,
    pub(super) rejected: EndCounts,
    pub(super) trail_samples: u64,
    pub(super) small_n_fallback_pixels: u64,
}

impl RowTallies {
    /// Count what the reduction did to one pixel.
    pub(super) fn count(&mut self, sample: &CombinedSample) {
        self.rejected = self.rejected.merged(sample.rejected);
        self.small_n_fallback_pixels += u64::from(sample.small_n_fallback);
    }

    /// The two tallies together.
    pub(super) const fn merged(self, other: Self) -> Self {
        Self {
            excluded: self.excluded.merged(other.excluded),
            kept: self.kept.merged(other.kept),
            rejected: self.rejected.merged(other.rejected),
            trail_samples: self.trail_samples + other.trail_samples,
            small_n_fallback_pixels: self.small_n_fallback_pixels + other.small_n_fallback_pixels,
        }
    }
}
