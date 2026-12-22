//! Putting every frame on one photometric scale before they are combined.
//!
//! Frames of the same field differ in sky level and transparency, so combining them raw would let
//! the brightest dominate and turn rejection into a vote about exposure. Each frame gets an affine
//! `gain`/`offset` per slot (a channel, or a color of a mosaic, whose colors drift apart over a
//! session of twilight flats), fitted against the set's reference ([`pair_fit`]) and then
//! re-expressed on the frame least noisy once normalized, whose scale the stack states
//! ([`norm_fit`]). The combine applies it as it gathers.
//!
//! `Normalization::Global` takes a frame's gain as the median ratio of the pixels bright in both,
//! and its offset from the two medians. `Normalization::Multiplicative` takes the ratio of medians.
//! Each pair of frames is measured over the pixels the two share. Frames gathered in each channel
//! by their own rule, a drizzle of mosaics, are measured one by one when some pair shares no pixel.

pub(crate) mod common_domain;
mod fit_scratch;
mod fit_side;
pub(crate) mod norm_fit;
mod pair_fit;
pub(crate) mod planned_normalization;

use arrayvec::ArrayVec;
use common::IntrospectEnum;

use crate::combine::error::StackError;

/// Frame normalization method applied before stacking.
///
/// `type_id` is this enum's identity to an introspecting consumer, which stores it: lens's graphs
/// held it as their normalization choice, so it is fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "a784ccc5-0139-4a2b-93ec-902d6212539d")]
pub enum Normalization {
    /// No normalization.
    None,
    /// Match global median and scale across frames (additive + scaling).
    /// Best for light frames.
    Global,
    /// Scale by ratio of medians (no additive offset).
    /// Best for flat frames where exposure varies.
    Multiplicative,
}

/// One slot's affine normalization, applied as `normalized = raw * gain + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SlotNorm {
    pub(crate) gain: f32,
    pub(crate) offset: f32,
}

impl SlotNorm {
    pub(super) const IDENTITY: Self = Self {
        gain: 1.0,
        offset: 0.0,
    };

    /// `gain = median_ref / median` for slot `slot` of the frame of `(idx, median)` against the
    /// reference's `(idx, median)`.
    ///
    /// # Errors
    /// [`StackError::NonPositiveMedian`] when a median is not positive: a ratio to it scales
    /// nothing, and unit gain in its place would combine the frame at a scale no one measured.
    pub(super) fn median_ratio(
        (idx, median): (usize, f32),
        (reference, reference_median): (usize, f32),
        slot: usize,
    ) -> Result<Self, StackError> {
        if median > 0.0 && reference_median > 0.0 {
            Ok(Self {
                gain: reference_median / median,
                offset: 0.0,
            })
        } else {
            let (idx, median) = if median > 0.0 {
                (reference, reference_median)
            } else {
                (idx, median)
            };
            Err(StackError::NonPositiveMedian { idx, slot, median })
        }
    }
}

/// A frame's affine normalization, one per
/// [`Slots`](crate::combine::frame_read::slots::Slots) slot.
#[derive(Debug, Clone)]
pub(crate) struct FrameNorm {
    pub(crate) slots: ArrayVec<SlotNorm, 3>,
}

impl FrameNorm {
    /// The norm of a frame of `slots` slots taken as it stands.
    pub(super) fn identity(slots: usize) -> Self {
        Self {
            slots: (0..slots).map(|_| SlotNorm::IDENTITY).collect(),
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
