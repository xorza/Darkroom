//! [`PairFit`]: one frame's norm, fitted against the reference's over the pixels both measured.

use arrayvec::ArrayVec;
use common::CancelToken;
use imaginarium::PlanarDesc;

use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::common_domain::CommonDomain;
use crate::combine::normalization::fit_scratch::FitScratch;
use crate::combine::normalization::fit_side::FitSide;
use crate::combine::normalization::{FrameNorm, Normalization, SlotNorm};
use crate::error::Cancelled;
use crate::frame_store::stratified_samples::StratifiedSamples;
use crate::math::statistics::median_mad::MedianMad;

/// Pairs further than this many σ above their median on both sides carry the lever arm the gain
/// is read from: at 5σ the noise in one pair's ratio is under a fifth of the ratio.
const LEVER_SIGMAS: f32 = 5.0;

/// Fewest lever-arm pairs whose median ratio is a gain. Fewer, and the field has no stars to
/// speak of: nothing in it measures a gain, as the ratio of two skies' spreads is that of their
/// noises.
const MIN_LEVER_PAIRS: usize = 16;

/// A median's standard error in σ of its samples per `1/√n`: `√(π/2)`, for a normal sample.
pub(super) const MEDIAN_ERROR: f64 = 1.253_314_137_315_500_3;

/// A normalization that fits each frame: an affine gain and offset, or a ratio of medians.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fitted {
    Global,
    Multiplicative,
}

impl Fitted {
    /// `normalization` as one that fits; `None` for [`Normalization::None`], which fits nothing.
    pub(super) const fn of(normalization: Normalization) -> Option<Self> {
        match normalization {
            Normalization::None => None,
            Normalization::Global => Some(Self::Global),
            Normalization::Multiplicative => Some(Self::Multiplicative),
        }
    }
}

/// One slot's norm and its gain's relative standard error, infinite for a gain nothing measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SlotEstimate {
    pub(super) norm: SlotNorm,
    pub(super) relative_error: f64,
}

impl SlotEstimate {
    /// The reference's own norm, which no estimate makes.
    pub(super) const EXACT_IDENTITY: Self = Self {
        norm: SlotNorm::IDENTITY,
        relative_error: 0.0,
    };
}

/// A gain, and its relative standard error.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MeasuredGain {
    gain: f32,
    relative_error: f64,
}

/// One frame against the reference, both of `desc` read in `slots`.
///
/// Each pair is fitted over its own overlap, so what one frame of a set misses costs no other
/// frame a pixel; and against the reference directly, not through another frame, whose noise the
/// chain would put into every scale.
#[derive(Debug, Clone, Copy)]
pub(super) struct PairFit<'a> {
    pub(super) frame: &'a FitSide<'a>,
    pub(super) reference: &'a FitSide<'a>,
    pub(super) desc: PlanarDesc,
    pub(super) slots: Slots,
    pub(super) kind: Fitted,
    pub(super) cancel: &'a CancelToken,
}

impl PairFit<'_> {
    pub(super) fn fit(&self, scratch: &mut FitScratch) -> Result<FrameNorm, StackError> {
        Ok(FrameNorm {
            slots: self
                .estimates(scratch)?
                .iter()
                .map(|estimate| estimate.norm)
                .collect(),
        })
    }

    /// Each slot's norm and its gain's error.
    ///
    /// Where both frames cover every pixel, a slot's median is the one its source was measured
    /// with, and its samples are spread over the whole slot; otherwise both are measured over the
    /// pixels the two share. A frame gathered in each channel by its own rule shares other pixels
    /// in each.
    ///
    /// # Errors
    /// [`StackError::NoCommonCoverage`] when the two share no pixel of a slot, and
    /// [`StackError::NonPositiveMedian`] for a ratio of medians one of which is not positive.
    pub(super) fn estimates(
        &self,
        scratch: &mut FitScratch,
    ) -> Result<ArrayVec<SlotEstimate, 3>, StackError> {
        let qualities = [&self.frame.planes.quality, &self.reference.planes.quality];
        let per_channel = qualities.iter().any(|quality| quality.per_channel());
        let gated = qualities.iter().any(|quality| !quality.is_none());
        let shared = (gated && !per_channel)
            .then(|| self.common_domain(0))
            .transpose()?;
        (0..self.slots.count())
            .map(|slot| {
                let own = match (&shared, self.slots.mosaic()) {
                    _ if per_channel => Some(self.common_domain(self.slots.channel(slot))?),
                    (Some(shared), Some(mosaic)) => Some(
                        shared
                            .restricted(
                                self.desc.size(),
                                |pos| mosaic.slot_at(pos) == slot,
                                self.cancel,
                            )?
                            .ok_or_else(|| self.nothing_shared())?,
                    ),
                    _ => None,
                };
                self.estimate(slot, own.as_ref().or(shared.as_ref()), scratch)
            })
            .collect()
    }

    fn common_domain(&self, channel: usize) -> Result<CommonDomain, StackError> {
        CommonDomain::build(
            [&self.frame.planes, &self.reference.planes],
            channel,
            self.cancel,
        )?
        .ok_or_else(|| self.nothing_shared())
    }

    const fn nothing_shared(&self) -> StackError {
        StackError::NoCommonCoverage {
            idx: self.frame.idx,
        }
    }

    /// `slot`'s norm over `domain`, or over every pixel.
    fn estimate(
        &self,
        slot: usize,
        domain: Option<&CommonDomain>,
        scratch: &mut FitScratch,
    ) -> Result<SlotEstimate, StackError> {
        let FitScratch {
            median,
            idxs,
            frame,
            reference,
            work,
        } = scratch;
        let channel = self.slots.channel(slot);
        let mut median_of = |side: &FitSide<'_>| match domain {
            Some(domain) => domain.median(side.planes.channels[channel], median, self.cancel),
            None => Ok(side.admitted.stats.medians[slot]),
        };
        let (ours, theirs) = (median_of(self.frame)?, median_of(self.reference)?);
        match self.kind {
            Fitted::Global => {
                if let Some(domain) = domain {
                    domain.stratified_idxs(idxs, self.cancel)?;
                } else {
                    let every = StratifiedSamples::new(self.desc.size(), self.slots.mosaic(), slot);
                    idxs.clear();
                    idxs.extend(every.idxs());
                }
                if idxs.is_empty() {
                    return Err(self.nothing_shared());
                }
                let samples_of =
                    |side: &FitSide<'_>, buffer: &mut Vec<f32>| match side.stored_samples(slot) {
                        Some(stored) if domain.is_none() => {
                            debug_assert_eq!(stored.len(), idxs.len());
                            buffer.clear();
                            buffer.extend_from_slice(stored);
                            Ok(())
                        }
                        _ => side.gather(channel, idxs, buffer, self.cancel),
                    };
                samples_of(self.frame, frame)?;
                samples_of(self.reference, reference)?;
                let measured = lever_gain(frame, reference, work, self.cancel)?;
                Ok(SlotEstimate {
                    norm: SlotNorm {
                        gain: measured.gain,
                        offset: theirs - ours * measured.gain,
                    },
                    relative_error: measured.relative_error,
                })
            }
            // Read at the same pixels, so the frames' structure cancels in the ratio.
            Fitted::Multiplicative => Ok(SlotEstimate {
                norm: SlotNorm::median_ratio(
                    (self.frame.idx, ours),
                    (self.reference.idx, theirs),
                    slot,
                )?,
                relative_error: 0.0,
            }),
        }
    }
}

/// The gain carrying `frame` onto `reference`, samples at the same pixels: the median ratio
/// `(y − m_y)/(x − m_x)` over the pairs bright on both sides, or 1 with an infinite error when
/// there are fewer than [`MIN_LEVER_PAIRS`]. `work` holds each side's copy and the ratios in turn.
///
/// The ratio is one star's own, so neither the sky's noise nor a frame's share of stars enters it,
/// and a saturated or variable star, a trail or a mis-registered corner moves the median by its
/// rank alone. Refused: a Deming fit over the pairs, which takes the scatter about the line for
/// one noise variance where it grows with the signal, by the seeing's difference among others, and
/// moves a sound ratio by up to a third.
fn lever_gain(
    frame: &[f32],
    reference: &[f32],
    work: &mut Vec<f32>,
    cancel: &CancelToken,
) -> Result<MeasuredGain, StackError> {
    let mut stats = |samples: &[f32]| -> Result<MedianMad, StackError> {
        Cancelled::check(cancel)?;
        work.clear();
        work.extend_from_slice(samples);
        Ok(MedianMad::of_mut(work))
    };
    let (ours, theirs) = (stats(frame)?, stats(reference)?);
    let (our_floor, their_floor) = (LEVER_SIGMAS * ours.sigma(), LEVER_SIGMAS * theirs.sigma());
    Cancelled::check(cancel)?;
    work.clear();
    work.extend(frame.iter().zip(reference).filter_map(|(&x, &y)| {
        let (x, y) = (x - ours.median, y - theirs.median);
        (x > our_floor && y > their_floor).then(|| y / x)
    }));
    if work.len() < MIN_LEVER_PAIRS {
        return Ok(MeasuredGain {
            gain: 1.0,
            relative_error: f64::INFINITY,
        });
    }
    let ratios = MedianMad::of_mut(work);
    Ok(MeasuredGain {
        gain: ratios.median,
        relative_error: MEDIAN_ERROR * f64::from(ratios.sigma())
            / (ratios.count as f64).sqrt()
            / f64::from(ratios.median),
    })
}
