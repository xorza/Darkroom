//! What one reduced pixel carries out of the combine, and the buffers that get it there.

use crate::combine::rejection::end_counts::EndCounts;
use crate::combine::rejection::scratch_buffers::ScratchBuffers;
use crate::frame::frame_norm::RowNorm;
use crate::image::flags::flag_counts::FlagCounts;
use crate::image::flags::quality_flags::QualityFlags;
use crate::scratch_pool::Scratch;

/// The flags a combine leaves a sample out for, while enough unflagged samples remain: each says
/// the value is not the photosite's own measurement. Saturation says it is a lower bound of it.
const SOFT_EXCLUDED: QualityFlags = QualityFlags::SATURATED
    .union(QualityFlags::DEFECT)
    .union(QualityFlags::COSMIC_RAY)
    .union(QualityFlags::REPAIRED)
    .union(QualityFlags::FLAT_FLOOR);

/// Everything one combine job needs beyond the pixels: the covering frames' samples packed to the
/// front, with their weights, flags and noise in the same order, and the rejection methods' own
/// working buffers.
///
/// Leased from a [`ScratchPool`](crate::scratch_pool::ScratchPool) shaped by the frame count. The
/// gather buffers are indexed directly, so they hold the frame count as their length.
#[derive(Debug, Default)]
pub(crate) struct CombineScratch {
    pub(super) values: Vec<f32>,
    pub(super) eff_weights: Vec<f32>,
    pub(super) sample_flags: Vec<u8>,
    pub(super) well_supported: Vec<bool>,
    /// The columns of [`NoiseCols`](crate::combine::reducer::pixel_samples::NoiseCols),
    /// filled only when the combine asked for noise.
    pub(super) noise_bg: Vec<f32>,
    pub(super) noise_sky: Vec<f32>,
    pub(super) noise_per_unit: Vec<f32>,
    /// Each frame's norms along the row being combined, [`MAX_SLOTS`] a frame.
    pub(super) row_norms: Vec<RowNorm>,
    pub(super) buffers: ScratchBuffers,
}

/// The slots a frame has at most: a channel or a color of a mosaic each.
const MAX_SLOTS: usize = 3;

impl CombineScratch {
    /// The bytes one scratch holds at most for `frame_count` frames: a value, weight, flag
    /// byte and support, three noise columns and a row's norms a frame, and the rejection methods' buffers.
    pub(crate) const fn heap_bytes(frame_count: usize) -> usize {
        frame_count
            .saturating_mul(
                5 * size_of::<f32>()
                    + size_of::<u8>()
                    + size_of::<bool>()
                    + MAX_SLOTS * size_of::<RowNorm>(),
            )
            .saturating_add(ScratchBuffers::heap_bytes(frame_count))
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
        fit_column(&mut self.values, frame_count);
        fit_column(&mut self.eff_weights, frame_count);
        fit_column(&mut self.sample_flags, frame_count);
        fit_column(&mut self.well_supported, frame_count);
        fit_column(&mut self.noise_bg, frame_count);
        fit_column(&mut self.noise_sky, frame_count);
        fit_column(&mut self.noise_per_unit, frame_count);
        fit_column(&mut self.row_norms, MAX_SLOTS * frame_count);
        self.buffers.reserve(frame_count);
    }

    fn has_shape(&self, frame_count: usize) -> bool {
        [
            self.values.len(),
            self.eff_weights.len(),
            self.sample_flags.len(),
            self.well_supported.len(),
            self.noise_bg.len(),
            self.noise_sky.len(),
            self.noise_per_unit.len(),
        ] == [frame_count; 7]
            && self.row_norms.len() == MAX_SLOTS * frame_count
    }
}

/// `column` at `len` samples, its allocation exactly that when it grows, as
/// [`CombineScratch::heap_bytes`] counts it: `resize` would round a small count up.
fn fit_column<T: Clone + Default>(column: &mut Vec<T>, len: usize) {
    column.reserve_exact(len.saturating_sub(column.len()));
    column.resize(len, T::default());
}

/// What a combine counts for its [`RunReport`](crate::RunReport): the flagged samples it left out,
/// those it kept, those the rejection took from either end, and the pixels the small-sample fallback
/// took. Each row task counts its own and the rows fold together.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct RowTallies {
    pub(super) excluded: FlagCounts,
    pub(super) kept: FlagCounts,
    pub(super) rejected: EndCounts,
    pub(super) small_n_fallback_pixels: u64,
}

impl RowTallies {
    /// The two tallies together.
    pub(super) const fn merged(self, other: Self) -> Self {
        Self {
            excluded: self.excluded.merged(other.excluded),
            kept: self.kept.merged(other.kept),
            rejected: self.rejected.merged(other.rejected),
            small_n_fallback_pixels: self.small_n_fallback_pixels + other.small_n_fallback_pixels,
        }
    }
}

/// One pixel's gather buffers, borrowed as slices so the gather loop stores into them directly.
#[derive(Debug)]
pub(super) struct GatheredSamples<'a> {
    pub(super) values: &'a mut [f32],
    pub(super) eff_weights: &'a mut [f32],
    pub(super) sample_flags: &'a mut [u8],
    /// [`GateSample::well_supported`](crate::combine::frame_read::frame_gate::GateSample) of each
    /// sample as gathered; not moved with the ones that stay.
    pub(super) well_supported: &'a [bool],
    pub(super) noise_bg: &'a mut [f32],
    pub(super) noise_sky: &'a mut [f32],
    pub(super) noise_per_unit: &'a mut [f32],
}

impl GatheredSamples<'_> {
    /// Leave out the doubtful of the first `count` samples, those with a flag [`SOFT_EXCLUDED`]
    /// names and those not well supported, keeping the rest in order with everything gathered
    /// beside them, when at least `min_survivors` others remain; otherwise keep every sample.
    /// Returns how many samples stay at the front, and counts each flagged sample in `tallies` as
    /// left out or as kept.
    ///
    /// A well supported sample whose only such flag is saturation is a lower bound. Above the
    /// weighted mean of the clean ones it stays: they are the samples that happened to read low,
    /// and the mean of them alone is further from the signal than the bound is. At or below that
    /// mean it says nothing and leaves.
    pub(super) fn leave_out_doubtful(
        &mut self,
        count: usize,
        min_survivors: usize,
        tallies: &mut RowTallies,
    ) -> usize {
        let soft = |byte: u8| QualityFlags::from_byte(byte).intersection(SOFT_EXCLUDED);
        let mut clean = 0;
        let mut weight = 0.0f64;
        let mut weighted = 0.0f64;
        for idx in 0..count {
            if self.well_supported[idx] && soft(self.sample_flags[idx]) == QualityFlags::default() {
                clean += 1;
                let sample_weight = f64::from(self.eff_weights[idx]);
                weight += sample_weight;
                weighted += sample_weight * f64::from(self.values[idx]);
            }
        }
        if clean == count {
            return count;
        }
        if clean < min_survivors {
            for &byte in &self.sample_flags[..count] {
                tallies.kept.tally(soft(byte));
            }
            return count;
        }
        let clean_mean = weighted / weight;
        let mut write = 0;
        for read in 0..count {
            let flags = soft(self.sample_flags[read]);
            let stays = self.well_supported[read]
                && (flags == QualityFlags::default()
                    || (flags == QualityFlags::SATURATED
                        && f64::from(self.values[read]) > clean_mean));
            if stays {
                tallies.kept.tally(flags);
                self.values[write] = self.values[read];
                self.eff_weights[write] = self.eff_weights[read];
                self.sample_flags[write] = self.sample_flags[read];
                self.noise_bg[write] = self.noise_bg[read];
                self.noise_sky[write] = self.noise_sky[read];
                self.noise_per_unit[write] = self.noise_per_unit[read];
                write += 1;
            } else {
                tallies.excluded.tally(flags);
            }
        }
        write
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
