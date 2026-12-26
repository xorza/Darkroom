//! [`Combiner`]: the one combine every stack goes through.

use crate::combine::combined::Combined;
use crate::combine::effective_gain::EffectiveGain;
use crate::combine::error::StackError;
use crate::combine::measured_set::frame_weights::FrameWeights;
use crate::combine::measured_set::sample_noise::SampleNoise;
use crate::combine::measured_set::{CombineRequest, MeasuredSet, quantization};
use crate::combine::planned_combine::PlannedCombine;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::small_n::{Fallback, SmallN};
use crate::combine::stored_set::StoredSet;
use crate::config_field::ConfigField;
use crate::error::{Cancelled, InvalidConfigField};
use crate::stack_product::weight_plane::WeightKind;

/// A [`StackConfig`] whose every parameter was checked, and the combine it asks for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Combiner {
    config: StackConfig,
}

impl Combiner {
    /// The combine `config` asks for.
    ///
    /// # Errors
    ///
    /// The first parameter outside its range: the survivor floor, the rejection's, or its
    /// small-sample floor.
    pub(crate) fn checked(config: StackConfig) -> Result<Self, InvalidConfigField> {
        ConfigField::count("min_survivors", config.min_survivors)
            .must_be("at least 1", config.min_survivors >= 1)?;
        if let Combine::RejectedMean {
            rejection,
            small_n,
            trails,
        } = &config.combine
        {
            rejection.validate()?;
            if let Some(trails) = trails {
                trails.validate(*rejection)?;
            }
            if let Some(small_n) = small_n {
                ConfigField::count("small_n.min_frames", small_n.min_frames).must_be(
                    "between 2 and 33",
                    (2..=SmallN::MAX_MIN_FRAMES).contains(&small_n.min_frames),
                )?;
            }
        }
        Ok(Self { config })
    }

    /// What a run's memory plan reads of the configuration.
    pub(crate) fn planned(&self) -> PlannedCombine {
        PlannedCombine {
            normalization: self.config.normalization,
            quality: self.config.quality,
            structure: self.config.combine.reads_structure(),
            trails: self.config.combine.trails().is_some(),
        }
    }

    /// Combine the frames of `set` into one stacked product.
    ///
    /// # Errors
    ///
    /// The normalization or the weighting finds a frame it cannot measure, a rejection needs a gain
    /// a frame does not state, or the run was cancelled.
    pub(crate) fn combine(&self, set: StoredSet) -> Result<Combined, StackError> {
        let StackConfig {
            combine,
            weighting,
            normalization,
            ..
        } = self.config;
        tracing::info!(
            origin = ?set.origin(),
            frame_count = set.frames().len(),
            ?combine,
            ?weighting,
            ?normalization,
            spilled = set.spilled_frames(),
            // Not "warped": a frame carries these when a warp produced them *or* when its source
            // declared pixels with no measurement.
            frame_quality = set.frames().iter().any(|frame| !frame.quality.is_none()),
            "Combining frames"
        );
        self.reduce(&MeasuredSet::new(set, normalization)?)
    }

    /// Reduce the frames of `set`, normalized, to one stacked product. Coverage gates a frame's
    /// contribution at a pixel while confidence divides its noise model.
    ///
    /// # Errors
    ///
    /// As [`Self::combine`], but for the normalization's. The chunk walk of a cancelled run
    /// abandons the output between chunks, leaving zeros wherever it stopped; the error keeps that
    /// partial image from being mistaken for a stack.
    pub(super) fn reduce(&self, set: &MeasuredSet) -> Result<Combined, StackError> {
        let StackConfig {
            combine,
            weighting,
            quality: requested,
            min_survivors,
            ..
        } = self.config;
        let frame_count = set.set.frames().len();
        if let Combine::RejectedMean {
            small_n: Some(small_n),
            ..
        } = combine
            && small_n.falls_back(frame_count)
        {
            tracing::warn!(
                frame_count,
                min_frames = small_n.min_frames,
                "too few frames for the configured rejection; every pixel combines by the fallback",
            );
        }
        let weights = match combine {
            Combine::Mean | Combine::RejectedMean { .. } => set.weights(weighting)?,
            Combine::Median => None,
        };

        // A median is not a linear combination, so it has no variance to report; resolving here
        // keeps the combine from allocating a plane it would leave empty.
        let planes = combine.planes(requested);
        let measures_noise = match combine {
            Combine::Median => false,
            Combine::Mean => planes.inverse_variance,
            Combine::RejectedMean { rejection, .. } => {
                rejection.measures_spread() || planes.inverse_variance
            }
        };
        let noise = measures_noise.then(|| SampleNoise::new(set.normalized()));
        if let Combine::RejectedMean { rejection, .. } = combine
            && rejection.uses_ccd_model()
            && let Some(idx) = noise.as_ref().and_then(SampleNoise::first_without_gain)
        {
            return Err(StackError::UnknownGain { idx });
        }

        // A master states the step of its inputs: the largest any frame contributes once its
        // normalization scaled it, whatever each pixel's survivors were.
        let quantization_sigma =
            quantization::largest_step(set.normalized().stats, set.norms.as_deref());

        let mut combined = set.process_chunked(CombineRequest {
            combine,
            weights: weights.as_ref(),
            planes,
            min_survivors,
            noise: noise.as_ref(),
        });

        // Every reduction leaves here, so none can hand back a partial stack as a whole one.
        Cancelled::check(set.set.cancel())?;
        let trails = combined.trails.take();
        let terms = set.terms(weights.as_ref());
        // A median's photon noise is no fixed share of the mean's.
        let electrons_per_unit = (!takes_medians(combine, frame_count))
            .then(|| terms.iter().collect::<EffectiveGain>().electrons_per_unit())
            .flatten();
        Ok(Combined {
            product: set.finish_product(combined, quantization_sigma, electrons_per_unit),
            terms,
            weight_kind: weights
                .as_ref()
                .map_or(WeightKind::Count, FrameWeights::kind),
            trails,
        })
    }
}

/// Whether `combine` takes the median of `frame_count` frames wherever all reach.
const fn takes_medians(combine: Combine, frame_count: usize) -> bool {
    match combine {
        Combine::Median => true,
        Combine::RejectedMean {
            small_n: Some(small_n),
            ..
        } => matches!(small_n.fallback_of(frame_count), Some(Fallback::Median)),
        Combine::Mean | Combine::RejectedMean { small_n: None, .. } => false,
    }
}

#[cfg(test)]
mod tests;
