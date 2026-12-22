//! [`Combiner`]: the one combine every stack goes through.

use crate::combine::error::StackError;
use crate::combine::measured_set::frame_weights::FrameWeights;
use crate::combine::measured_set::sample_noise::SampleNoise;
use crate::combine::measured_set::{CombineRequest, MeasuredSet, quantization};
use crate::combine::planned_combine::PlannedCombine;
use crate::combine::reducer::combined_sample::CombinedSample;
use crate::combine::reducer::rejected_mean::{RejectedMean, mean_of_all};
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::small_n::SmallN;
use crate::combine::stored_set::StoredSet;
use crate::config_field::ConfigField;
use crate::error::{Cancelled, InvalidConfigField};
use crate::stack_product::StackProduct;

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
        if let Combine::RejectedMean { rejection, small_n } = &config.combine {
            rejection.validate()?;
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
    pub(crate) const fn planned(&self) -> PlannedCombine {
        PlannedCombine {
            normalization: self.config.normalization,
            quality: self.config.quality,
        }
    }

    /// Combine the frames of `set` into one stacked product.
    ///
    /// # Errors
    ///
    /// The normalization or the weighting finds a frame it cannot measure, a rejection needs a gain
    /// a frame does not state, or the run was cancelled.
    pub(crate) fn combine(&self, set: StoredSet) -> Result<StackProduct, StackError> {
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
            disk_tier = set.tier().spills(),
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
    pub(super) fn reduce(&self, set: &MeasuredSet) -> Result<StackProduct, StackError> {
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
            Combine::Mean | Combine::RejectedMean { .. } => {
                FrameWeights::resolve(weighting, set.normalized())?
            }
            Combine::Median => None,
        };

        // A median is not a linear combination, so it has no variance to report; resolving here
        // keeps the reducer from allocating a plane it would drop.
        let planes = combine.planes(requested);
        let quality = SampleQuality::of(planes);

        // A master states the step of its inputs: the largest any frame contributes once its
        // normalization scaled it, whatever each pixel's survivors were.
        let quantization_sigma =
            quantization::largest_step(set.normalized().stats, set.norms.as_deref());

        let combined = match combine {
            Combine::Median => {
                let request = CombineRequest {
                    weights: None,
                    planes,
                    min_survivors,
                    noise: None,
                };
                set.process_chunked(request, |samples, _| {
                    CombinedSample::of_median(samples, quality)
                })
            }
            Combine::Mean => {
                let noise = planes
                    .inverse_variance
                    .then(|| SampleNoise::new(set.normalized()));
                let request = CombineRequest {
                    weights: weights.as_ref(),
                    planes,
                    min_survivors,
                    noise: noise.as_ref(),
                };
                set.process_chunked(request, |samples, _| mean_of_all(&samples, quality))
            }
            Combine::RejectedMean { rejection, small_n } => {
                let noise = (rejection.measures_spread() || planes.inverse_variance)
                    .then(|| SampleNoise::new(set.normalized()));
                if rejection.uses_ccd_model()
                    && let Some(idx) = noise.as_ref().and_then(SampleNoise::first_without_gain)
                {
                    return Err(StackError::UnknownGain { idx });
                }
                let request = CombineRequest {
                    weights: weights.as_ref(),
                    planes,
                    min_survivors,
                    noise: noise.as_ref(),
                };
                let mean = RejectedMean {
                    rejection,
                    small_n,
                    min_survivors,
                    quality,
                };
                set.process_chunked(request, mean.reducer())
            }
        };

        // Every reduction leaves here, so none can hand back a partial stack as a whole one.
        Cancelled::check(set.set.cancel())?;
        Ok(set.finish_product(combined, quantization_sigma))
    }
}

#[cfg(test)]
mod tests;
