//! [`FitScratch`]: the buffers one worker's fits reuse from pair to pair.

use crate::combine::normalization::background_fit::BackgroundFit;
use crate::math::statistics::radix_median::RadixMedian;
use crate::scratch_pool::Shapeless;

/// The buffers one worker's fits reuse from one slot of a pair to the next: the median's
/// histogram, the sampled pixels, each side's samples where they are gathered, and the copy a
/// side's statistics and the bright pixels' ratios take in turn, and the background fit's own.
#[derive(Debug, Default)]
pub(crate) struct FitScratch {
    pub(super) median: RadixMedian,
    pub(super) idxs: Vec<usize>,
    pub(super) frame: Vec<f32>,
    pub(super) reference: Vec<f32>,
    pub(super) work: Vec<f32>,
    pub(super) background: BackgroundFit,
}

impl Shapeless for FitScratch {}
