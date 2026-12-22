//! [`RejectedMean`]: a pixel's samples rejected, then averaged, or combined by the small-sample
//! fallback at a pixel too few frames reached.

use std::ops::Range;

use crate::combine::reducer::combined_sample::CombinedSample;
use crate::combine::reducer::pixel_samples::PixelSamples;
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::end_counts::EndCounts;
use crate::combine::rejection::scratch_buffers::ScratchBuffers;
use crate::combine::rejection::sorted_samples::SortedSamples;
use crate::combine::stack_config::small_n::{Fallback, SmallN};
use crate::math::sum;
use crate::stack_product::PixelQuality;

/// What a [`Combine::RejectedMean`](crate::Combine::RejectedMean) reduces each pixel to: its
/// samples rejected by `rejection`, which keeps at least `min_survivors`, then averaged by their
/// weights, with `quality` beside the value. A pixel with fewer samples than `small_n` asks for is
/// combined by its fallback, whatever the stack's frame count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RejectedMean {
    pub(crate) rejection: Rejection,
    pub(crate) small_n: Option<SmallN>,
    pub(crate) min_survivors: usize,
    pub(crate) quality: SampleQuality,
}

impl RejectedMean {
    /// The reducer of each pixel, its constants resolved once.
    ///
    /// The quality planes of a pixel the band decided state the variance of the clipped mean, which
    /// choosing the survivors from the data makes `1/tv` times the survivors' as fixed
    /// ([`Rejection::band_variance`]), whether or not the band cut a sample: the inverse variance
    /// is multiplied by `tv`, and the dispersion, whose survivors scatter as a Gaussian truncated
    /// to the band, `σ²·tv`, by `1/tv²`. At ±2.5σ `tv` is 0.911, and ten frames' planes read 6%
    /// and 12.5% low without it; the correction is asymptotic and overstates them a little at so
    /// few, the conservative side. A trim's planes state the trimmed mean's variance: the model's
    /// by [`TrimScratch::variance_ratio`], the scatter's by [`trimmed_dispersion`].
    ///
    /// [`TrimScratch::variance_ratio`]: crate::combine::rejection::scratch_buffers::TrimScratch::variance_ratio
    ///
    /// Only the mean is weighted; the rejection decides survivors from the values alone, as
    /// `ImageIntegration`, Siril and DSS do. It also keeps GESD a valid test: its critical values
    /// come from the t-distribution for `n` iid observations, and there is no weighted form.
    pub(crate) fn reducer(
        self,
    ) -> impl Fn(PixelSamples<'_>, &mut ScratchBuffers) -> CombinedSample + Sync + Copy {
        let Self {
            rejection,
            small_n,
            min_survivors,
            quality,
        } = self;
        let band_variance = rejection.band_variance().unwrap_or(1.0);
        let inverse_variance_correction = band_variance as f32;
        let dispersion_correction = (1.0 / (band_variance * band_variance)) as f32;
        move |samples, scratch| {
            let count = samples.values.len();
            debug_assert_eq!(count, samples.weights.len());
            if let Some(small_n) = small_n.filter(|small_n| small_n.falls_back(count)) {
                // One or two samples' median is their mean, whose variance is exact.
                let sample = match small_n.fallback {
                    Fallback::Median if count > 2 => {
                        CombinedSample::of_small_median(samples, quality)
                    }
                    Fallback::Median | Fallback::Mean => mean_of_all(&samples, quality),
                };
                return CombinedSample {
                    small_n_fallback: true,
                    ..sample
                };
            }
            let min_survivors = rejection.survivor_floor(count, min_survivors);
            if count <= min_survivors {
                return mean_of_all(&samples, quality);
            }

            scratch.sorted.fill(samples.values);
            let window = rejection.surviving_window(scratch, samples.noise, min_survivors);
            let poss = &scratch.sorted.poss()[window.clone()];
            scratch.weights.clear();
            scratch
                .weights
                .extend(poss.iter().map(|&pos| samples.weights[pos as usize]));
            let rejected = EndCounts {
                low: window.start,
                high: count - window.end,
            };
            let value =
                sum::weighted_mean_f32(&scratch.sorted.values()[window.clone()], &scratch.weights);
            let sample = match quality {
                SampleQuality::Measured => {
                    let mut sample = CombinedSample::from_survivors(
                        value,
                        &samples,
                        poss.iter().map(|&pos| pos as usize),
                    );
                    if let Rejection::Trim(_) = rejection {
                        let ratio = scratch.methods.trim.variance_ratio(rejected, count);
                        sample.inverse_variance =
                            (f64::from(sample.inverse_variance) / ratio) as f32;
                        sample.dispersion =
                            trimmed_dispersion(&scratch.sorted, window, samples.weights);
                    } else {
                        sample.inverse_variance *= inverse_variance_correction;
                        sample.dispersion *= dispersion_correction;
                    }
                    sample
                }
                SampleQuality::ValueOnly => CombinedSample::value_only(value),
            };
            CombinedSample { rejected, ..sample }
        }
    }
}

/// The variance of the mean of `sorted`'s samples in `kept`, `weights` by gather position, as the
/// samples' scatter shows it: Tukey and McLaughlin's `S²/((h − 1)·Σw)` over the `h` kept (1963),
/// `S²` the weighted squares of every sample about their mean, each trimmed one moved to the nearest
/// kept. The kept samples' own scatter leaves out the tails the trim took, and reads 37 to 45% low.
/// NaN for one kept sample, whose scatter says nothing.
fn trimmed_dispersion(sorted: &SortedSamples, kept: Range<usize>, weights: &[f32]) -> f32 {
    let values = sorted.values();
    let (low, high) = (values[kept.start], values[kept.end - 1]);
    let winsorized = || {
        values.iter().zip(sorted.poss()).map(|(&value, &pos)| {
            (
                f64::from(value.clamp(low, high)),
                f64::from(weights[pos as usize]),
            )
        })
    };
    let (total, sum) = winsorized().fold((0.0, 0.0), |(total, sum), (value, weight)| {
        (total + weight, sum + weight * value)
    });
    let mean = sum / total;
    let squares: f64 = winsorized()
        .map(|(value, weight)| weight * (value - mean) * (value - mean))
        .sum();
    let kept_weight: f64 = sorted.poss()[kept.clone()]
        .iter()
        .map(|&pos| f64::from(weights[pos as usize]))
        .sum();
    if kept.len() > 1 && kept_weight > 0.0 {
        (squares / ((kept.len() - 1) as f64 * kept_weight)) as f32
    } else {
        PixelQuality::UNMEASURED.dispersion
    }
}

/// The weighted mean of every sample of `samples`, with `quality` beside it: the reducer of a
/// [`Combine::Mean`](crate::Combine::Mean), and of a pixel no rejection takes a sample from.
pub(crate) fn mean_of_all(samples: &PixelSamples<'_>, quality: SampleQuality) -> CombinedSample {
    let value = sum::weighted_mean_f32(samples.values, samples.weights);
    match quality {
        SampleQuality::Measured => {
            CombinedSample::from_survivors(value, samples, 0..samples.values.len())
        }
        SampleQuality::ValueOnly => CombinedSample::value_only(value),
    }
}

#[cfg(test)]
mod tests;
