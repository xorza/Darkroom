//! [`PairFit`]: one frame's norm, fitted against the reference's over the pixels both measured.

use arrayvec::ArrayVec;
use common::{CancelToken, USizeRect2};
use imaginarium::PlanarDesc;

use crate::combine::error::StackError;
use crate::combine::frame_read::frame_gate::FrameGate;
use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::common_domain::CommonDomain;
use crate::combine::normalization::fit_scratch::FitScratch;
use crate::combine::normalization::fit_side::FitSide;
use crate::combine::normalization::measured_gain::MeasuredGain;
use crate::error::Cancelled;
use crate::frame::frame_norm::{BgMatch, FrameNorm, GainSource, SlotNorm};
use crate::frame_store::stratified_samples::StratifiedSamples;
use crate::math::statistics::MEDIAN_ERROR;
use crate::math::statistics::median_mad::MedianMad;
use crate::math::statistics::radix_median::RadixMedian;

/// Pairs further than this many σ above their median on both sides carry the lever arm the gain
/// is read from: at 5σ the noise in one pair's ratio is under a fifth of the ratio.
const LEVER_SIGMAS: f32 = 5.0;

/// Fewest lever-arm pairs whose median ratio is a gain. Fewer, and the field has no stars to
/// speak of: nothing in it measures a gain, as the ratio of two skies' spreads is that of their
/// noises.
const MIN_LEVER_PAIRS: usize = 16;

/// A normalization that fits each frame: a gain and a background, or a ratio of medians.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fitted {
    Global,
    Multiplicative,
}

impl Fitted {
    /// `normalization` as one that fits; `None` for [`Normalization::None`], which fits nothing.
    pub(crate) const fn of(normalization: Normalization) -> Option<Self> {
        match normalization {
            Normalization::None => None,
            Normalization::Global => Some(Self::Global),
            Normalization::Multiplicative => Some(Self::Multiplicative),
        }
    }
}

/// The gains that carry a frame onto the reference, one a slot, and what they were measured on.
#[derive(Debug)]
struct PairGains {
    slots: ArrayVec<f32, 3>,
    source: GainSource,
}

/// One frame against the reference, both of `desc` read in `slots`.
///
/// Each pair is fitted over its own overlap, so what one frame of a set misses costs no other
/// frame a pixel; and against the reference directly, not through another frame, whose noise the
/// chain would put into every scale.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PairFit<'a> {
    pub(crate) frame: &'a FitSide<'a>,
    pub(crate) reference: &'a FitSide<'a>,
    /// The gains the frame's stars gave, one a slot, which a global fit takes over its pixels'.
    pub(crate) stars: Option<&'a [MeasuredGain]>,
    pub(crate) desc: PlanarDesc,
    pub(crate) slots: Slots,
    pub(crate) kind: Fitted,
    pub(crate) cancel: &'a CancelToken,
}

impl PairFit<'_> {
    /// The frame's norm.
    ///
    /// Where both frames cover every pixel, a slot's median is the one its source was measured
    /// with, and its samples are spread over the whole slot; otherwise both are measured over the
    /// pixels the two share. A global fit puts the frame's background on the reference's, at the
    /// gains [`Self::gains`] decides first, by a [`BgFit`](super::bg_fit::BgFit), or by the two
    /// medians where the shared pixels are too few for one.
    ///
    /// # Errors
    /// [`StackError::NoCommonCoverage`] when the two share no pixel of a slot, and
    /// [`StackError::NonPositiveMedian`] for a ratio of medians one of which is not positive.
    pub(crate) fn fit(&self, scratch: &mut FitScratch) -> Result<FrameNorm, StackError> {
        let qualities = [&self.frame.planes.quality, &self.reference.planes.quality];
        let gated = qualities.iter().any(|quality| !quality.is_none());
        let shared = gated.then(|| self.common_domain()).transpose()?;
        let shared = shared.as_ref();
        match self.kind {
            Fitted::Global => {
                let PairGains { slots, source } = self.gains(shared, scratch)?;
                // Where the frame's norm is read: at every pixel the frame has.
                let read = FrameGate::of_chunk(&self.frame.planes).bounds(self.desc.size());
                let slots = slots
                    .into_iter()
                    .enumerate()
                    .map(|(slot, gain)| {
                        let own = self.own_domain(shared, slot)?;
                        let bg =
                            self.bg_match(slot, gain, own.as_ref().or(shared), read, scratch)?;
                        Ok(SlotNorm { gain, bg })
                    })
                    .collect::<Result<_, StackError>>()?;
                Ok(FrameNorm { slots, source })
            }
            // Read at the same pixels, so the frames' structure cancels in the ratio.
            Fitted::Multiplicative => {
                let slots = (0..self.slots.count())
                    .map(|slot| {
                        let own = self.own_domain(shared, slot)?;
                        let mut median_of = |side: &FitSide<'_>| {
                            self.median(side, slot, own.as_ref().or(shared), &mut scratch.median)
                                .map(|median| (side.idx, median))
                        };
                        median_ratio(median_of(self.frame)?, median_of(self.reference)?, slot)
                    })
                    .collect::<Result<_, _>>()?;
                Ok(FrameNorm {
                    slots,
                    source: GainSource::Medians,
                })
            }
        }
    }

    fn common_domain(&self) -> Result<CommonDomain, StackError> {
        CommonDomain::build([&self.frame.planes, &self.reference.planes], self.cancel)?
            .ok_or_else(|| self.nothing_shared())
    }

    /// The pixels of `shared` one color of a mosaic has; `None` where `slot` is a channel, which
    /// has all of them, or the two frames share every pixel.
    fn own_domain(
        &self,
        shared: Option<&CommonDomain>,
        slot: usize,
    ) -> Result<Option<CommonDomain>, StackError> {
        let (Some(shared), Some(mosaic)) = (shared, self.slots.mosaic()) else {
            return Ok(None);
        };
        shared
            .restricted(
                self.desc.size(),
                |pos| mosaic.slot_at(pos) == slot,
                self.cancel,
            )?
            .ok_or_else(|| self.nothing_shared())
            .map(Some)
    }

    const fn nothing_shared(&self) -> StackError {
        StackError::NoCommonCoverage {
            idx: self.frame.idx,
        }
    }

    /// The gains of a global fit, all of one source: the stars' where the frame has them, else
    /// those of the pixels bright in both, which a slot with too few of them takes from the slot
    /// that measured best, and where no slot has enough, the gain the two frames' domains state,
    /// 1 where one states none.
    fn gains(
        &self,
        shared: Option<&CommonDomain>,
        scratch: &mut FitScratch,
    ) -> Result<PairGains, StackError> {
        let of = |gains: &[MeasuredGain], source| PairGains {
            slots: gains.iter().map(|measured| measured.gain).collect(),
            source,
        };
        if let Some(stars) = self.stars {
            return Ok(of(stars, GainSource::Stars));
        }
        let measured: ArrayVec<Option<MeasuredGain>, 3> = (0..self.slots.count())
            .map(|slot| {
                let own = self.own_domain(shared, slot)?;
                self.gather(slot, own.as_ref().or(shared), scratch)?;
                let FitScratch {
                    frame,
                    reference,
                    work,
                    ..
                } = &mut *scratch;
                lever_gain(frame, reference, work, self.cancel)
            })
            .collect::<Result<_, _>>()?;
        if let Some(gains) = MeasuredGain::shared(&measured) {
            return Ok(of(&gains, GainSource::Pixels));
        }
        let [ours, theirs] =
            [self.frame, self.reference].map(|side| side.admitted.facts.domain.as_ref());
        let stated = ours.zip(theirs).map_or(1.0, |(ours, theirs)| {
            ours.conversion_to(theirs)
                .expect("the pair's sample domains were admitted as convertible")
                .gain
        });
        Ok(PairGains {
            slots: measured.iter().map(|_| stated as f32).collect(),
            source: GainSource::Assumed,
        })
    }

    /// `side`'s median of `slot` over `domain`, or over every pixel.
    fn median(
        &self,
        side: &FitSide<'_>,
        slot: usize,
        domain: Option<&CommonDomain>,
        median: &mut RadixMedian,
    ) -> Result<f32, StackError> {
        match domain {
            Some(domain) => {
                let values = side.planes.channels[self.slots.channel(slot)];
                Ok(domain.median(values, median, self.cancel)?)
            }
            None => Ok(side.admitted.stats.medians[slot]),
        }
    }

    /// Both frames' samples of `slot` at the same pixels, spread over `domain` or over every
    /// pixel, into `scratch`.
    fn gather(
        &self,
        slot: usize,
        domain: Option<&CommonDomain>,
        scratch: &mut FitScratch,
    ) -> Result<(), StackError> {
        let FitScratch {
            idxs,
            frame,
            reference,
            ..
        } = scratch;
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
        for (side, samples) in [(self.frame, frame), (self.reference, reference)] {
            match side.stored_samples(slot) {
                Some(stored) if domain.is_none() => {
                    debug_assert_eq!(stored.len(), idxs.len());
                    samples.clear();
                    samples.extend_from_slice(stored);
                }
                _ => side.gather(self.slots.channel(slot), idxs, samples, self.cancel)?,
            }
        }
        Ok(())
    }

    /// What `slot` of the frame, scaled by `gain`, lacks to the reference's background, over
    /// `domain` or over every pixel, to be read over `read`.
    fn bg_match(
        &self,
        slot: usize,
        gain: f32,
        domain: Option<&CommonDomain>,
        read: USizeRect2,
        scratch: &mut FitScratch,
    ) -> Result<BgMatch, StackError> {
        self.gather(slot, domain, scratch)?;
        let FitScratch {
            median,
            idxs,
            frame,
            reference,
            bg_fit,
            ..
        } = scratch;
        let differences = frame
            .iter()
            .zip(&*reference)
            .map(|(&ours, &theirs)| theirs - gain * ours);
        if let Some(terms) = bg_fit.fit(self.desc.size(), idxs, differences, read) {
            return Ok(BgMatch::Quadratic(terms));
        }
        let theirs = self.median(self.reference, slot, domain, median)?;
        let ours = self.median(self.frame, slot, domain, median)?;
        Ok(BgMatch::Constant(theirs - ours * gain))
    }
}

/// `gain = median_ref / median` for slot `slot` of the frame of `(idx, median)` against the
/// reference's `(idx, median)`.
///
/// # Errors
/// [`StackError::NonPositiveMedian`] when a median is not positive: a ratio to it scales nothing,
/// and unit gain in its place would combine the frame at a scale no one measured.
fn median_ratio(
    (idx, median): (usize, f32),
    (reference, reference_median): (usize, f32),
    slot: usize,
) -> Result<SlotNorm, StackError> {
    if median > 0.0 && reference_median > 0.0 {
        Ok(SlotNorm::constant(reference_median / median, 0.0))
    } else {
        let (idx, median) = if median > 0.0 {
            (reference, reference_median)
        } else {
            (idx, median)
        };
        Err(StackError::NonPositiveMedian { idx, slot, median })
    }
}

/// The gain carrying `frame` onto `reference`, samples at the same pixels: the median ratio
/// `(y − m_y)/(x − m_x)` over the pairs bright on both sides; `None` when there are fewer than
/// [`MIN_LEVER_PAIRS`]. `work` holds each side's copy and the ratios in turn.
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
) -> Result<Option<MeasuredGain>, StackError> {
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
        (x > our_floor && y > their_floor).then_some(y / x)
    }));
    if work.len() < MIN_LEVER_PAIRS {
        return Ok(None);
    }
    let count = work.len() as f64;
    let ratios = MedianMad::of_mut(work);
    let error = MEDIAN_ERROR * f64::from(ratios.sigma()) / count.sqrt();
    Ok(Some(MeasuredGain {
        gain: ratios.median,
        relative_error: error / f64::from(ratios.median),
    }))
}
