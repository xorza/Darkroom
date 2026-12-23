//! [`PlannedPair`]: the fit of one frame as a memory plan prices it, before its frames exist.

use imaginarium::PlanarDesc;

use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::background_fit::BackgroundFit;
use crate::combine::normalization::common_domain::CommonDomain;
use crate::frame_store::stratified_samples::StratifiedSamples;
use crate::math::statistics::radix_median::RadixMedian;

/// The fit of one frame of `desc`, read in `slots`, to its reference under `normalization`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlannedPair {
    pub(crate) desc: PlanarDesc,
    pub(crate) slots: Slots,
    pub(crate) normalization: Normalization,
}

impl PlannedPair {
    /// The most bytes [`PairFit::estimates`] holds: the pair's mask of shared pixels, one more for
    /// a color of a mosaic, a median's histogram, and for a fitted gain its largest slot's sample
    /// indices, both frames' samples, one copy of them and the background fit's. A pair that covers
    /// every pixel holds no mask, and no histogram.
    ///
    /// [`PairFit::estimates`]: crate::combine::normalization::pair_fit::PairFit::estimates
    pub(crate) fn heap_bytes(self) -> usize {
        let Self {
            desc,
            slots,
            normalization,
        } = self;
        let most_samples = (0..slots.count())
            .map(|slot| StratifiedSamples::new(desc.size(), slots.mosaic(), slot).len())
            .max()
            .unwrap_or(0);
        let mask = CommonDomain::heap_bytes(desc.pixel_count());
        let masks = mask * (1 + usize::from(slots.mosaic().is_some()));
        let medians = masks + RadixMedian::HISTOGRAM_BYTES;
        let samples = most_samples * (size_of::<usize>() + 3 * size_of::<f32>())
            + BackgroundFit::heap_bytes(desc.size(), most_samples);
        match normalization {
            Normalization::None => 0,
            Normalization::Multiplicative => medians,
            Normalization::Global => medians + samples,
        }
    }
}
