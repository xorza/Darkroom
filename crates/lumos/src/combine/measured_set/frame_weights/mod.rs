//! [`FrameWeights`]: each frame's weight in the mean, per slot.

use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::normalized_stats::NormalizedStats;
use crate::frame::frame_stats::FrameStats;
use crate::stack_product::weight_plane::WeightKind;

/// Each frame's weight per slot, not normalized.
///
/// `Weighting::Noise` gives `1/(gain·σ)²`, σ the frame's measured background noise in that slot
/// and `gain` its normalization: the inverse variance of the frame as combined. So where no warp
/// averaged and no flat amplified the samples the weight plane, `Σwᵢ` over the survivors, is the
/// inverse variance of their mean. Per slot, because a frame with a bad blue channel is noisier in
/// blue only. `Weighting::PointSource` divides each by its frame's FWHM over the reference's.
#[derive(Debug)]
pub(crate) struct FrameWeights {
    slots: Slots,
    /// Frame-major, `slots.count()` per frame.
    values: Vec<f32>,
    kind: WeightKind,
}

impl FrameWeights {
    /// Each frame's inverse noise variance.
    ///
    /// # Errors
    /// [`StackError::NoNoiseToWeigh`] for a frame with no measured noise in a slot.
    pub(crate) fn inverse_variance<'a>(
        frames: NormalizedStats<'a, impl IntoIterator<Item = &'a FrameStats>>,
    ) -> Result<Self, StackError> {
        let NormalizedStats {
            stats,
            norms: frame_norms,
            slots,
        } = frames;
        let mut values = Vec::new();
        for (idx, stats) in stats.into_iter().enumerate() {
            for slot in 0..slots.count() {
                let gain = frame_norms.map_or(1.0, |norms| norms[idx].slots[slot].gain);
                // The frame's noise where no flat amplified it, as normalization scaled it: the
                // flat's gain changes across the frame, not between frames.
                let variance = stats.ccd_noise(slot).at(1.0).bg * gain * gain;
                let weight = 1.0 / variance;
                if !weight.is_finite() {
                    return Err(StackError::NoNoiseToWeigh { idx });
                }
                values.push(weight);
            }
        }
        Ok(Self {
            slots,
            values,
            kind: WeightKind::InverseVariance,
        })
    }

    /// Each frame's weight over the width of its stars, `widths` a frame.
    pub(crate) fn over_widths(mut self, widths: &[f32]) -> Self {
        debug_assert_eq!(self.values.len(), widths.len() * self.slots.count());
        for (weights, width) in self.values.chunks_exact_mut(self.slots.count()).zip(widths) {
            for weight in weights {
                *weight /= width;
            }
        }
        self.kind = WeightKind::PointSource;
        self
    }

    /// What the plane of their sums is.
    pub(crate) const fn kind(&self) -> WeightKind {
        self.kind
    }

    pub(crate) fn weight(&self, frame: usize, slot: usize) -> f32 {
        debug_assert!(slot < self.slots.count());
        self.values[frame * self.slots.count() + slot]
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::iter;

    use crate::combine::frame_read::slots::Slots;
    use crate::combine::measured_set::frame_weights::FrameWeights;
    use crate::stack_product::weight_plane::WeightKind;

    impl FrameWeights {
        /// `weights`, one a frame and the same in each of `slots`: what a test of the gather sets
        /// apart from any noise.
        pub(crate) fn of_frames(weights: &[f32], slots: Slots) -> Self {
            Self {
                slots,
                values: weights
                    .iter()
                    .flat_map(|&weight| iter::repeat_n(weight, slots.count()))
                    .collect(),
                kind: WeightKind::InverseVariance,
            }
        }
    }
}

#[cfg(test)]
mod tests;
