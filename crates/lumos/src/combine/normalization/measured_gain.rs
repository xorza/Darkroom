//! [`MeasuredGain`]: the gain between one slot of two frames, and how well it was measured.

use arrayvec::ArrayVec;

/// The gain that carries one slot of a frame onto the reference, and its relative standard error.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeasuredGain {
    pub(crate) gain: f32,
    pub(crate) relative_error: f64,
}

impl MeasuredGain {
    /// Each slot's own gain of `measured`, or for a slot without one that of the slot that measured
    /// its own best; `None` when none did.
    ///
    /// The exposure and the haze are the frame's, and the air tells its colors apart by far less
    /// than a guess misses them by, so a frame's slots never mix a measured gain with another kind.
    pub(crate) fn shared(measured: &[Option<Self>]) -> Option<ArrayVec<Self, 3>> {
        let best = measured
            .iter()
            .flatten()
            .copied()
            .min_by(|a, b| a.relative_error.total_cmp(&b.relative_error))?;
        Some(measured.iter().map(|own| own.unwrap_or(best)).collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::combine::normalization::measured_gain::MeasuredGain;

    /// The slot without a gain takes that of the smallest error, the last's 3, not the first's.
    #[test]
    fn a_slot_without_a_gain_takes_the_best_measured() {
        let measured = |gain, relative_error| {
            Some(MeasuredGain {
                gain,
                relative_error,
            })
        };
        let gains = |slots: &[Option<MeasuredGain>]| {
            MeasuredGain::shared(slots).map(|gains| {
                let gains: Vec<f32> = gains.iter().map(|measured| measured.gain).collect();
                gains
            })
        };
        assert_eq!(
            gains(&[measured(2.0, 0.02), None, measured(3.0, 0.01)]),
            Some(vec![2.0, 3.0, 3.0])
        );
        assert_eq!(gains(&[None; 3]), None);
    }
}
