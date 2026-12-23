//! Per-thread working buffers the rejection methods refill for every pixel.

use std::num::NonZeroU32;

use crate::combine::rejection::end_counts::EndCounts;
use crate::combine::rejection::normal_scores::NormalScores;
use crate::combine::rejection::sorted_samples::SortedSamples;
use crate::math::{normal, students_t};

/// Working state for the GESD test: the critical values by the count of samples a removal is made
/// from.
///
/// A critical value depends only on that count and alpha, not on the pixel, so one table serves
/// every pixel of a run whatever its coverage. Entries are NaN until a pixel needs them.
#[derive(Debug, Default)]
pub(crate) struct GesdScratch {
    critical_values: Vec<f64>,
    alpha: f32,
}

impl GesdScratch {
    /// Room for the critical values of up to `frame_count` samples, so no pixel allocates; the
    /// values already found stay.
    fn reserve(&mut self, frame_count: usize) {
        let table = frame_count + 1;
        self.critical_values
            .reserve_exact(table.saturating_sub(self.critical_values.len()));
    }

    /// The bytes [`Self::reserve`] holds for `frame_count` samples.
    const fn heap_bytes(frame_count: usize) -> usize {
        frame_count
            .saturating_add(1)
            .saturating_mul(size_of::<f64>())
    }

    /// Forget the critical values when alpha changed.
    pub(crate) fn prepare(&mut self, alpha: f32) {
        if self.alpha.to_bits() != alpha.to_bits() {
            self.critical_values.clear();
            self.alpha = alpha;
        }
    }

    /// Rosner's critical value for a removal from `live ≥ 3` samples:
    /// `λ = (L − 1)·t / √((L − 2 + t²)·L)`, with `t` the `1 − α/(2L)` quantile of Student's t at
    /// `L − 2` degrees of freedom, taken from its upper tail `α/(2L)`, so the least α keeps its
    /// digits.
    pub(super) fn critical_value(&mut self, live: usize) -> f64 {
        debug_assert!(live >= 3);
        if self.critical_values.len() <= live {
            self.critical_values.resize(live + 1, f64::NAN);
        }
        if self.critical_values[live].is_nan() {
            let count = live as f64;
            let df = u32::try_from(live - 2)
                .ok()
                .and_then(NonZeroU32::new)
                .expect("three samples leave one degree of freedom, and a count fits u32");
            let t = students_t::upper_quantile(df, f64::from(self.alpha) / (2.0 * count));
            self.critical_values[live] =
                (count - 1.0) / (count * (1.0 + (count - 2.0) / (t * t))).sqrt();
        }
        self.critical_values[live]
    }
}

/// What a trim's variance is of its survivors' taken as fixed, kept for the last cut: every pixel
/// that all frames cover asks for the same one.
#[derive(Debug, Default)]
pub(crate) struct TrimScratch {
    cut: EndCounts,
    count: usize,
    ratio: f64,
}

impl TrimScratch {
    /// The variance of the mean of `count` Gaussian samples less `cut`, over the variance `σ²/h` of
    /// the `h` left taken as fixed. The trimmed mean's is `v/((1 − a − b)²·n)`, `v` the variance of a
    /// unit normal winsorized at its `a` and `1 − b` quantiles, `a` and `b` the shares cut (Huber,
    /// *Robust Statistics*, §3.3), so the ratio is `v/(1 − a − b)`: a trim that takes the farthest
    /// samples leaves a better mean than as many taken blindly.
    pub(crate) fn variance_ratio(&mut self, cut: EndCounts, count: usize) -> f64 {
        debug_assert!(cut.low + cut.high < count);
        if (self.cut, self.count) != (cut, count) {
            // The mean and the second moment of the tail held at its quantile, with the density
            // there, which the normal's truncated moments read.
            let tail = |dropped: usize| {
                if dropped == 0 {
                    return [0.0; 3];
                }
                let share = dropped as f64 / count as f64;
                let reach = -normal::quantile(share);
                let density = normal::pdf(reach);
                [
                    share * reach - density,
                    share * reach * reach - reach * density,
                    share,
                ]
            };
            let [low_mean, low_square, low_share] = tail(cut.low);
            let [high_mean, high_square, high_share] = tail(cut.high);
            let kept = 1.0 - low_share - high_share;
            let mean = high_mean - low_mean;
            let variance = kept + low_square + high_square - mean * mean;
            *self = Self {
                cut,
                count,
                ratio: variance / kept,
            };
        }
        self.ratio
    }
}

/// The buffers a rejection method works in while the driver holds the sorted samples.
#[derive(Debug, Default)]
pub(crate) struct MethodScratch {
    /// A method's own copy of the window: the winsorized estimate's clamped one, a sigma clip's
    /// residuals.
    pub(crate) column: Vec<f32>,
    pub(crate) scores: NormalScores,
    pub(crate) gesd: GesdScratch,
    pub(crate) trim: TrimScratch,
}

/// Per-thread scratch buffers for the combine.
///
/// Leased from a [`ScratchPool`](crate::scratch_pool::ScratchPool) per job
/// and reused across all of its pixels, so after the first pixel nothing here allocates.
#[derive(Debug, Default)]
pub(crate) struct ScratchBuffers {
    pub(crate) sorted: SortedSamples,
    /// Whether each sample survives, by gather position.
    pub(crate) survives: Vec<bool>,
    pub(crate) methods: MethodScratch,
}

impl ScratchBuffers {
    /// Room for `frame_count` samples, so the per-pixel refills never allocate. The buffers a
    /// pixel refills are emptied first, so a lease that held samples keeps its size, not twice it.
    pub(crate) fn reserve(&mut self, frame_count: usize) {
        let Self {
            sorted,
            survives,
            methods,
        } = self;
        sorted.reserve(frame_count);
        survives.clear();
        survives.reserve_exact(frame_count);
        methods.column.clear();
        methods.column.reserve_exact(frame_count);
        methods.scores.reserve(frame_count);
        methods.gesd.reserve(frame_count);
    }

    /// The bytes the buffers hold at most for `frame_count` samples.
    pub(crate) const fn heap_bytes(frame_count: usize) -> usize {
        SortedSamples::heap_bytes(frame_count)
            .saturating_add(frame_count.saturating_mul(size_of::<bool>() + size_of::<f32>()))
            .saturating_add(NormalScores::heap_bytes(frame_count))
            .saturating_add(GesdScratch::heap_bytes(frame_count))
    }
}

#[cfg(test)]
mod tests {
    use crate::combine::rejection::scratch_buffers::ScratchBuffers;

    /// A lease that held a pixel's eight samples keeps room for eight when it is fitted again, not
    /// sixteen: the buffers a pixel refills are emptied before the reserve, and the GESD table
    /// keeps the critical value it found, for 4 samples, beside room for 8 + 1.
    #[test]
    fn a_refit_scratch_keeps_its_size() {
        let mut scratch = ScratchBuffers::default();
        scratch.reserve(8);
        scratch.survives.extend([true; 8]);
        scratch.methods.column.extend([1.0; 8]);
        scratch.methods.gesd.prepare(0.05);
        let found = scratch.methods.gesd.critical_value(4);
        scratch.reserve(8);
        assert_eq!(scratch.survives.capacity(), 8);
        assert_eq!(scratch.methods.column.capacity(), 8);
        assert_eq!(scratch.methods.gesd.critical_values.capacity(), 9);
        assert_eq!(scratch.methods.gesd.critical_value(4), found);
    }
}
