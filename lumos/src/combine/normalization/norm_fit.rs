//! [`NormFit`]: a set's frames, put on one photometric scale.

use arrayvec::ArrayVec;
use common::{CancelToken, Libm, PerWorker, par};
use rayon::prelude::*;

use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::fit_scratch::FitScratch;
use crate::combine::normalization::fit_side::FitSide;
use crate::combine::normalization::pair_fit::{Fitted, MEDIAN_ERROR, PairFit, SlotEstimate};
use crate::combine::normalization::{FrameNorm, Normalization, SlotNorm};
use crate::error::Cancelled;
use crate::frame::frame_stats::SlotSpread;
use crate::frame_store::stored_frame::StoredFrame;
use crate::image::metadata::sample_domain::DomainMap;
use crate::math::statistics::subsample::MAX_STATISTIC_SAMPLES;

/// The relative variance of a `1.4826·MAD` estimate of σ per `1/n`: the standard deviation's
/// `1/2` over the MAD's 36.75% efficiency, for a normal sample.
const MAD_SIGMA_VARIANCE: f64 = 1.3605;

/// A set whose frames are measured in `slots` against frame `reference`, which each of them
/// overlaps where any two do: a registered set's reference, or the first of a set nothing moved.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NormFit<'a> {
    pub(crate) frames: &'a [StoredFrame],
    pub(crate) reference: usize,
    pub(crate) slots: Slots,
    pub(crate) cancel: &'a CancelToken,
}

impl NormFit<'_> {
    /// The per-frame affine every frame of the set is combined through, or `None` when every
    /// frame is taken as it stands.
    ///
    /// Expressed in the domain of the first frame that declares one — the domain the stacked
    /// product records. With no normalization each frame is only converted into it (gain `scale_i /
    /// scale_ref`, offset from the pedestals); a fitted normalization maps every frame onto the
    /// scale of the frame least noisy once normalized, so its gains and offsets are then converted
    /// from that frame's domain the same way.
    pub(crate) fn norms(
        self,
        normalization: Normalization,
    ) -> Result<Option<Vec<FrameNorm>>, StackError> {
        let to_domain = domain_maps(self.frames);
        let Some(kind) = Fitted::of(normalization) else {
            return Ok(to_domain
                .iter()
                .any(|&map| map != DomainMap::IDENTITY)
                .then(|| {
                    to_domain
                        .iter()
                        .map(|map| FrameNorm {
                            slots: (0..self.slots.count())
                                .map(|_| SlotNorm {
                                    gain: map.gain as f32,
                                    offset: map.offset as f32,
                                })
                                .collect(),
                        })
                        .collect()
                }));
        };
        Cancelled::check(self.cancel)?;
        let per_channel = self.frames.iter().any(|frame| frame.quality.per_channel());
        let mut norms = if per_channel {
            choose_per_channel(self.pairwise(kind)?, self.per_frame(kind))?
        } else {
            self.fitted(kind)?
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
        // then carries those into the shared domain: `map(gain·x + offset)`.
        let map = to_domain[scale];
        if map != DomainMap::IDENTITY {
            for slot in norms.iter_mut().flat_map(|norm| norm.slots.iter_mut()) {
                slot.gain = (map.gain * f64::from(slot.gain)) as f32;
                slot.offset = (map.gain * f64::from(slot.offset) + map.offset) as f32;
            }
        }
        Ok(Some(norms))
    }

    /// Each frame's norm against the reference, over the pixels the two share.
    fn fitted(self, kind: Fitted) -> Result<Vec<FrameNorm>, StackError> {
        self.each_pair(
            FrameNorm::identity(self.slots.count()),
            |frame, reference, scratch| self.pair(frame, reference, kind).fit(scratch),
        )
    }

    /// Each frame of a set gathered in each channel by its own rule — a mosaic drizzled into the
    /// channels of its colors — against the reference; `None` for one that shares no pixel of some
    /// channel with it.
    ///
    /// The pixels every frame reached are no domain for these: each frame's drops reach a color at
    /// only part of the grid (at scale 2 and pixfrac 1, a Bayer red at 9 output pixels of 16), so
    /// their intersection thins out with every frame added. A pair keeps as many as two frames
    /// share. Above scale 1 a pair can still share none: two frames a photosite apart put one's red
    /// where the other's green fell.
    fn pairwise(self, kind: Fitted) -> Result<Vec<Option<ArrayVec<SlotEstimate, 3>>>, StackError> {
        let own = (0..self.slots.count())
            .map(|_| SlotEstimate::EXACT_IDENTITY)
            .collect();
        self.each_pair(Some(own), |frame, reference, scratch| {
            match self.pair(frame, reference, kind).estimates(scratch) {
                Ok(estimates) => Ok(Some(estimates)),
                Err(StackError::NoCommonCoverage { .. }) => Ok(None),
                Err(error) => Err(error),
            }
        })
    }

    const fn pair<'a>(
        &'a self,
        frame: &'a FitSide<'a>,
        reference: &'a FitSide<'a>,
        kind: Fitted,
    ) -> PairFit<'a> {
        PairFit {
            frame,
            reference,
            desc: self.frames[0].image.desc,
            slots: self.slots,
            kind,
            cancel: self.cancel,
        }
    }

    /// `fit` of each frame against the reference, a frame a job, in order; the reference's own is
    /// `own`.
    fn each_pair<T: Clone + Send + Sync>(
        self,
        own: T,
        fit: impl Fn(&FitSide<'_>, &FitSide<'_>, &mut FitScratch) -> Result<T, StackError> + Sync,
    ) -> Result<Vec<T>, StackError> {
        let reference = FitSide::of_stored(self.frames, self.reference);
        let scratches = PerWorker::new(FitScratch::default);
        par::into_iter(0..self.frames.len())
            .map(|idx| {
                if idx == self.reference {
                    return Ok(own.clone());
                }
                let frame = FitSide::of_stored(self.frames, idx);
                fit(&frame, &reference, &mut scratches.get())
            })
            .collect()
    }

    /// The norms of frames gathered in each channel by their own rule, measured one by one from the
    /// statistics each source was measured with, as Siril's default normalization and PixInsight's
    /// measure each frame: no pixel is paired, so no pair of frames has to share one.
    ///
    /// A slot's location is its source median. Its scale is its robust spread with the white noise
    /// taken out, `√(spread² − σ²)`: the signal's own spread, which a frame's transparency scales,
    /// where the spread alone would read a noisier frame as a brighter one. Subtracting variances
    /// is exact for independent Gaussian parts and an approximation otherwise; `σ` is the noise
    /// where no flat amplified it, so on a vignetted frame a little noise is left in, alike in
    /// every frame of one setup. `Global` takes the gain as the reference's scale over the frame's
    /// and puts the medians on each other; `Multiplicative` takes the ratio of the medians.
    ///
    /// A slot whose `spread² − σ²` does not clear [`SIGNAL_SIGNIFICANCE`] standard errors of its
    /// own estimate holds no signal to scale by: on pure noise the difference scatters about zero.
    ///
    /// Each estimate carries its gain's relative standard error, the reference's and the frame's
    /// added in quadrature: for `Global` each scale's, half the relative error of `spread² − σ²`;
    /// for `Multiplicative` each median's, `√(π/2)·spread/√n` (the spread, not the noise, since two
    /// frames measured over different pixels differ by their structure too). A frame measured
    /// without its spread has no error to state, an infinite one.
    ///
    /// # Errors
    /// [`StackError::NoSignalScale`] for a `Global` slot without a significant signal spread, and
    /// as [`SlotNorm::median_ratio`] for `Multiplicative`.
    fn per_frame(self, kind: Fitted) -> Result<Vec<ArrayVec<SlotEstimate, 3>>, StackError> {
        let frames = self.frames;
        let reference = self.reference;
        let medians: Vec<ArrayVec<f32, 3>> = frames
            .iter()
            .map(|frame| frame.admitted.stats.medians.clone())
            .collect();
        let spread = |idx: usize, slot: usize| {
            frames[idx]
                .admitted
                .stats
                .spread
                .as_ref()
                .map(|spread| spread[slot])
        };
        let scale = |idx: usize, slot: usize| -> Result<MeasuredScale, StackError> {
            let stats = &frames[idx].admitted.stats;
            let spread = spread(idx, slot)
                .expect("a frame gathered per channel was measured with its spread");
            let noise = stats.slot_noise(slot);
            let signal = f64::from(spread.sigma).libm_powi(2) - f64::from(noise).libm_powi(2);
            if signal > SIGNAL_SIGNIFICANCE * spread_variance_error(spread, noise) {
                Ok(MeasuredScale {
                    scale: signal.sqrt(),
                    relative_error: signal_variance_error(spread, noise) / (2.0 * signal),
                })
            } else {
                Err(StackError::NoSignalScale {
                    idx,
                    slot,
                    spread: spread.sigma,
                    noise,
                })
            }
        };
        let median_error = |idx: usize, slot: usize| {
            spread(idx, slot).map_or(f64::INFINITY, |spread| {
                MEDIAN_ERROR * f64::from(spread.sigma)
                    / (spread.samples.max(1) as f64).sqrt()
                    / f64::from(medians[idx][slot])
            })
        };
        frames
            .iter()
            .enumerate()
            .map(|(idx, frame)| {
                (0..frame.admitted.stats.medians.len())
                    .map(|slot| {
                        if idx == reference {
                            return Ok(SlotEstimate::EXACT_IDENTITY);
                        }
                        match kind {
                            Fitted::Global => {
                                let (ours, theirs) = (scale(idx, slot)?, scale(reference, slot)?);
                                let gain = (theirs.scale / ours.scale) as f32;
                                Ok(SlotEstimate {
                                    norm: SlotNorm {
                                        gain,
                                        offset: medians[reference][slot]
                                            - medians[idx][slot] * gain,
                                    },
                                    relative_error: ours
                                        .relative_error
                                        .libm_hypot(theirs.relative_error),
                                })
                            }
                            Fitted::Multiplicative => Ok(SlotEstimate {
                                norm: SlotNorm::median_ratio(
                                    (idx, medians[idx][slot]),
                                    (reference, medians[reference][slot]),
                                    slot,
                                )?,
                                relative_error: median_error(idx, slot)
                                    .libm_hypot(median_error(reference, slot)),
                            }),
                        }
                    })
                    .collect()
            })
            .collect()
    }
}

/// The norms of frames gathered per channel: the pairwise ones when every pair shares pixels and
/// each pair's gain is no less precise than the per-frame estimate of the same frame and slot; the
/// per-frame ones otherwise, for every frame. The per-frame estimator also carries a bias its error
/// does not state — two frames measured over different pixels — so a tie goes to the pairs.
///
/// # Errors
/// The per-frame estimator's, when the pairs do not stand.
fn choose_per_channel(
    pairwise: Vec<Option<ArrayVec<SlotEstimate, 3>>>,
    per_frame: Result<Vec<ArrayVec<SlotEstimate, 3>>, StackError>,
) -> Result<Vec<FrameNorm>, StackError> {
    let shared: Option<Vec<ArrayVec<SlotEstimate, 3>>> = pairwise.into_iter().collect();
    let pairs = shared.filter(|pairs| {
        per_frame.as_ref().map_or(true, |per_frame| {
            pairs
                .iter()
                .flatten()
                .zip(per_frame.iter().flatten())
                .all(|(pair, single)| pair.relative_error <= single.relative_error)
        })
    });
    tracing::debug!(pairwise = pairs.is_some(), "Chose the per-channel norms");
    Ok(pairs
        .map_or(per_frame, Ok)?
        .into_iter()
        .map(|slots| FrameNorm {
            slots: slots.iter().map(|estimate| estimate.norm).collect(),
        })
        .collect())
}

/// The map that expresses each frame in the domain of the first frame declaring one; the identity
/// for a frame that declares none, or when none does.
///
/// The combine's constructors admit the set's facts first ([`SetFacts`]), so every declared domain
/// converts.
///
/// [`SetFacts`]: crate::ingest::set_facts::SetFacts
fn domain_maps(frames: &[StoredFrame]) -> Vec<DomainMap> {
    let reference = frames
        .iter()
        .find_map(|frame| frame.admitted.facts.domain.as_ref());
    frames
        .iter()
        .map(|frame| match (&frame.admitted.facts.domain, reference) {
            (Some(domain), Some(reference)) => domain
                .conversion_to(reference)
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
/// signal best. Frame `k`'s norm `y = g_k·x + o_k` is inverted on each: `g_i' = g_i/g_k` and
/// `o_i' = (o_i − o_k)/g_k`, in f64 and rounded once, and frame `k` becomes the identity. Rejection
/// and weights see every frame scaled alike, so only the level the stack states moves.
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
            let base_gain = f64::from(base.gain);
            let gain = f64::from(slot.gain) / base_gain;
            let offset = (f64::from(slot.offset) - f64::from(base.offset)) / base_gain;
            *slot = SlotNorm {
                gain: gain as f32,
                offset: offset as f32,
            };
        }
    }
    scale
}

/// A slot's signal scale, `√(spread² − σ²)`, and its relative standard error.
#[derive(Debug, Clone, Copy)]
struct MeasuredScale {
    scale: f64,
    relative_error: f64,
}

/// Standard errors of its own estimate that a slot's `spread² − σ²` has to clear to count as
/// signal: at 3, pure Gaussian noise passes once in about 740 slots, and that one is still refused
/// loud enough to name, as no other wrong gain would be.
const SIGNAL_SIGNIFICANCE: f64 = 3.0;

/// The standard error of `spread² − σ²` on pure Gaussian noise of σ `noise`: each side a
/// `1.4826·MAD` estimate of σ, whose variance is `σ²/(2n)` over its 36.75% efficiency against the
/// standard deviation, `1.3605·σ²/n`, so `5.442·σ⁴/n` for its square. The spread takes `n` from its
/// own count; the white noise from pairs of photosites on rows thinned to
/// [`MAX_STATISTIC_SAMPLES`] per color, taken here as the smaller of that and the spread's count.
fn spread_variance_error(spread: SlotSpread, noise: f32) -> f64 {
    squared_spreads_error(noise, spread, noise)
}

/// The standard error of `spread² − σ²` where the spread holds signal as well: each square's
/// relative variance `4 · 1.3605/n` at its own size, `σ_spread⁴` and `σ⁴`, the counts as
/// [`spread_variance_error`] takes them.
fn signal_variance_error(spread: SlotSpread, noise: f32) -> f64 {
    squared_spreads_error(spread.sigma, spread, noise)
}

/// The standard error of `spread² − noise²` for a spread of size `spread_sigma` over
/// `spread.samples` and a noise over the thinned pairs.
fn squared_spreads_error(spread_sigma: f32, spread: SlotSpread, noise: f32) -> f64 {
    let spread_samples = spread.samples.max(1) as f64;
    let noise_samples = spread.samples.clamp(1, MAX_STATISTIC_SAMPLES) as f64;
    (4.0 * MAD_SIGMA_VARIANCE
        * (f64::from(spread_sigma).libm_powi(4) / spread_samples
            + f64::from(noise).libm_powi(4) / noise_samples))
        .sqrt()
}
