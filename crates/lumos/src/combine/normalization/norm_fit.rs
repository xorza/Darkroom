//! [`NormFit`]: a set's frames, put on one photometric scale.

use common::{CancelToken, Libm, PerWorker, par};
use rayon::prelude::*;

use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::fit_scratch::FitScratch;
use crate::combine::normalization::fit_side::FitSide;
use crate::combine::normalization::pair_fit::{Fitted, PairFit};
use crate::error::Cancelled;
use crate::frame::frame_norm::{FrameNorm, GainSource, SlotNorm};
use crate::frame_store::stored_frame::StoredFrame;
use crate::image::metadata::sample_domain::{DomainMap, SampleDomain};

/// A set whose frames are measured in `slots` against frame `reference`, which each of them
/// overlaps where any two do: a registered set's reference, or the first of a set nothing moved.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NormFit<'a> {
    pub(crate) frames: &'a [StoredFrame],
    pub(crate) reference: usize,
    /// The domain the norms map every frame into; `None` when no frame declares one.
    pub(crate) domain: Option<&'a SampleDomain>,
    pub(crate) slots: Slots,
    pub(crate) cancel: &'a CancelToken,
}

impl NormFit<'_> {
    /// The norm every frame of the set is combined through, or `None` when every frame is taken as
    /// it stands. Frames fitted to the reference as they were stored bring theirs.
    ///
    /// Expressed in the set's domain, which the stacked product states. With no normalization each frame is only converted into it (gain `scale_i /
    /// scale_ref`, offset from the pedestals); a fitted normalization maps every frame onto the
    /// scale of the frame least noisy once normalized, so its gains and backgrounds are then
    /// converted from that frame's domain the same way.
    pub(crate) fn norms(
        self,
        normalization: Normalization,
    ) -> Result<Option<Vec<FrameNorm>>, StackError> {
        let to_domain = domain_maps(self.frames, self.domain);
        let Some(kind) = Fitted::of(normalization) else {
            return Ok(to_domain
                .iter()
                .any(|&map| map != DomainMap::IDENTITY)
                .then(|| {
                    to_domain
                        .iter()
                        .map(|&map| FrameNorm {
                            slots: (0..self.slots.count())
                                .map(|_| SlotNorm::IDENTITY.mapped(map))
                                .collect(),
                            source: GainSource::Stated,
                        })
                        .collect()
                }));
        };
        Cancelled::check(self.cancel)?;
        let stored: Option<Vec<FrameNorm>> =
            self.frames.iter().map(|frame| frame.norm.clone()).collect();
        debug_assert!(
            stored.is_some() || self.frames.iter().all(|frame| frame.norm.is_none()),
            "a set is fitted whole as it is stored, or not at all"
        );
        let mut norms = match stored {
            Some(stored) => stored,
            None => self.fitted(kind)?,
        };
        let scale = rebase_on_least_noisy(&mut norms, self.frames);
        tracing::info!(
            frame_count = self.frames.len(),
            slots = self.slots.count(),
            fitted_to = self.reference,
            scale_of = scale,
            ?normalization,
            "Computed normalization"
        );
        // A fitted norm lands each frame on the scale frame's raw values; that frame's own map
        // then carries those into the shared domain.
        let map = to_domain[scale];
        if map != DomainMap::IDENTITY {
            for slot in norms.iter_mut().flat_map(|norm| norm.slots.iter_mut()) {
                *slot = slot.mapped(map);
            }
        }
        Ok(Some(norms))
    }

    /// Each frame's norm against the reference, over the pixels the two share, a frame a job.
    fn fitted(self, kind: Fitted) -> Result<Vec<FrameNorm>, StackError> {
        let reference = FitSide::of_stored(self.frames, self.reference);
        let scratches = PerWorker::new(FitScratch::default);
        par::into_iter(0..self.frames.len())
            .map(|idx| {
                if idx == self.reference {
                    return Ok(FrameNorm::identity(self.slots.count()));
                }
                PairFit {
                    frame: &FitSide::of_stored(self.frames, idx),
                    reference: &reference,
                    stars: None,
                    desc: self.frames[0].image.desc,
                    slots: self.slots,
                    kind,
                    cancel: self.cancel,
                }
                .fit(&mut scratches.get())
            })
            .collect()
    }
}

/// The map that expresses each frame in the domain `target`; the identity for a frame that declares
/// none.
///
/// The combine's constructors admit the set's facts first ([`SetFacts`]), which holds every two
/// declared domains to convert.
///
/// [`SetFacts`]: crate::ingest::set_facts::SetFacts
fn domain_maps(frames: &[StoredFrame], target: Option<&SampleDomain>) -> Vec<DomainMap> {
    debug_assert!(
        target.is_some()
            || frames
                .iter()
                .all(|frame| frame.admitted.facts.domain.is_none()),
        "a set of a declared domain has one"
    );
    frames
        .iter()
        .map(|frame| match (&frame.admitted.facts.domain, target) {
            (Some(domain), Some(target)) => domain
                .conversion_to(target)
                .expect("the frame set's sample domains were validated as convertible"),
            _ => DomainMap::IDENTITY,
        })
        .collect()
}

/// Re-expresses `norms`, fitted against one frame, on the frame least noisy once normalized (the
/// lowest mean of `(gain·σ)²` over its slots, the first on a tie) and returns it.
///
/// A frame thin cloud dimmed has less sky noise, as its sky fell with its signal, and its norm
/// multiplies both back: the stack takes its photometric scale from the frame whose scale holds its
/// signal best, and its mean level ([`SlotNorm::rebased`]). Rejection and weights see every frame
/// scaled alike, so only the level the stack states moves.
fn rebase_on_least_noisy(norms: &mut [FrameNorm], frames: &[StoredFrame]) -> usize {
    let normalized_variance = |norm: &FrameNorm, frame: &StoredFrame| {
        norm.slots
            .iter()
            .enumerate()
            .map(|(slot, slot_norm)| {
                (f64::from(slot_norm.gain) * f64::from(frame.admitted.stats.slot_noise(slot)))
                    .libm_powi(2)
            })
            .sum::<f64>()
    };
    let scale = (0..norms.len())
        .map(|idx| normalized_variance(&norms[idx], &frames[idx]))
        .enumerate()
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(idx, _)| idx)
        .expect("normalization requires frames");
    let base = norms[scale].slots.clone();
    debug_assert!(base.iter().all(|slot| slot.gain.is_finite()));
    debug_assert!(
        base.iter().all(|slot| slot.gain > 0.0),
        "every fit's gain is positive"
    );
    for norm in norms.iter_mut() {
        for (slot, base) in norm.slots.iter_mut().zip(&base) {
            *slot = slot.rebased(*base);
        }
    }
    scale
}
