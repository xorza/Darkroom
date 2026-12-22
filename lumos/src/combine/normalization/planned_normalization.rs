//! [`PlannedNormalization`]: a normalization as a memory plan prices it, before its frames exist.

use imaginarium::PlanarDesc;

use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::common_domain::CommonDomain;
use crate::frame_store::stratified_samples::StratifiedSamples;
use crate::math::statistics::radix_median::RadixMedian;

/// A normalization a memory plan prices before its frames exist: `frame_count` frames of
/// `desc` read in `slots`, measured by `threads` workers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlannedNormalization {
    pub(crate) frame_count: usize,
    pub(crate) desc: PlanarDesc,
    pub(crate) slots: Slots,
    pub(crate) normalization: Normalization,
    pub(crate) threads: usize,
}

impl PlannedNormalization {
    /// The most bytes [`NormFit::norms`] holds: on each worker one pair's mask of shared pixels,
    /// one more for a color of a mosaic, a median's histogram, and for a fitted gain its largest
    /// slot's sample indices, both frames' samples and one copy of them. A pair that covers every
    /// pixel holds no mask, and no histogram.
    ///
    /// [`NormFit::norms`]: crate::combine::normalization::norm_fit::NormFit::norms
    pub(crate) fn heap_bytes(self) -> usize {
        let Self {
            frame_count,
            desc,
            slots,
            normalization,
            threads,
        } = self;
        let most_samples = (0..slots.count())
            .map(|slot| StratifiedSamples::new(desc.size(), slots.mosaic(), slot).len())
            .max()
            .unwrap_or(0);
        let mask = CommonDomain::heap_bytes(desc.pixel_count());
        let masks = mask * (1 + usize::from(slots.mosaic().is_some()));
        let medians = masks + RadixMedian::HISTOGRAM_BYTES;
        let samples = most_samples * (size_of::<usize>() + 3 * size_of::<f32>());
        let pair = match normalization {
            Normalization::None => 0,
            Normalization::Multiplicative => medians,
            Normalization::Global => medians + samples,
        };
        threads.min(frame_count) * pair
    }
}
