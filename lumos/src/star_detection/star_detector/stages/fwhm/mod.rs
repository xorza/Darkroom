//! FWHM estimation stage: a manual value, an estimate from bright stars, or disabled.

use crate::math::statistics;
use crate::star_detection::convolution::{MAX_FWHM, MIN_FWHM};
use crate::star_detection::resources::DetectionResources;
use crate::star_detection::star::Star;
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detection_config::extraction_config::ExtractionConfig;
use crate::star_detection::star_detection_config::filter_config::FilterConfig;
use crate::star_detection::star_detection_config::fwhm_config::FwhmConfig;
use crate::star_detection::star_detector::detection_result::FwhmSource;
use crate::star_detection::star_detector::stages::FwhmSpread;
use crate::star_detection::star_detector::stages::detect::{Candidates, DetectionInput};
use crate::star_detection::star_detector::stages::filter::FilterRejection;
use crate::star_detection::star_detector::stages::prepared_frame::{MeasureRequest, PreparedFrame};

/// The σ past the median at which a star's FWHM is an outlier; the filter's default clip.
const FWHM_OUTLIER_SIGMA: f32 = 3.0;

/// The FWHM estimate from a frame's bright stars, with `fallback` the configured seed.
#[derive(Debug, Clone, Copy)]
pub(super) struct BrightStars<'a> {
    pub(super) frame: &'a PreparedFrame,
    pub(super) config: &'a StarDetectionConfig,
    pub(super) fallback: f32,
}

impl BrightStars<'_> {
    /// Detect bright stars on the detection plane without a matched filter, measure them on the
    /// measurement plane, and estimate the FWHM from them.
    ///
    /// The stamp radius and the moments' weighting width scale with the FWHM they assume, so a star
    /// measured at a far-off seed is biased toward it (a wide star clipped by a small stamp reads
    /// narrow). The first measurement uses the seed; a second at the first estimate's radius
    /// corrects for it.
    pub(super) fn fwhm(self, resources: &mut DetectionResources) -> FwhmSource {
        let Self {
            frame,
            config,
            fallback,
        } = self;
        let first_pass_config = ExtractionConfig {
            sigma_threshold: config.extraction.sigma_threshold
                * config.fwhm.estimation_sigma_factor,
            min_area: 3,
            ..config.extraction.clone()
        };
        let plane = frame.detection_plane(None, config, resources);
        let candidates = Candidates::detect(
            DetectionInput {
                plane: &plane,
                no_data: frame.no_data.as_deref(),
            },
            &first_pass_config,
            resources,
        );
        drop(plane);
        tracing::debug!(
            "FWHM estimation: first pass detected {} bright star candidates",
            candidates.regions.len()
        );

        let estimator = Estimator {
            fwhm: &config.fwhm,
            filter: &config.filter,
            fallback,
        };
        let at = |seed: f32, resources: &mut DetectionResources| {
            let DetectionResources {
                measured,
                stars,
                values,
                deviations,
                ..
            } = resources;
            frame.measure_stars(
                MeasureRequest {
                    regions: &candidates.regions,
                    config: &config.measurement,
                    expected_fwhm: Some(seed),
                },
                measured,
                stars,
            );
            estimator.estimate(stars, values, deviations)
        };
        let first = at(fallback, resources);
        let estimate = match first {
            FwhmSource::Estimated { fwhm, .. } => match at(fwhm, resources) {
                second @ FwhmSource::Estimated { .. } => second,
                FwhmSource::Configured(_) | FwhmSource::Disabled => first,
            },
            FwhmSource::Configured(_) | FwhmSource::Disabled => first,
        };
        candidates.release(resources);
        estimate
    }
}

/// What an estimate reads: the estimation settings, the quality filter, and the fallback FWHM.
#[derive(Debug, Clone, Copy)]
struct Estimator<'a> {
    fwhm: &'a FwhmConfig,
    filter: &'a FilterConfig,
    fallback: f32,
}

impl Estimator<'_> {
    /// Estimate FWHM from detected stars: keep those passing the quality filter
    /// ([`FilterRejection::of`]) with a plausible FWHM, reject those past [`FWHM_OUTLIER_SIGMA`] σ
    /// of their median (σ from the MAD, [`FwhmSpread`]), and take the median of the rest. `fwhms`
    /// and `deviations` are scratch.
    fn estimate(
        self,
        stars: &[Star],
        fwhms: &mut Vec<f32>,
        deviations: &mut Vec<f32>,
    ) -> FwhmSource {
        let Self {
            fwhm: fwhm_config,
            filter: filter_config,
            fallback,
        } = self;
        let min_stars = fwhm_config.min_stars;

        fwhms.clear();
        fwhms.extend(
            stars
                .iter()
                .filter(|s| {
                    !s.saturated
                        && FilterRejection::of(s, filter_config).is_none()
                        && (MIN_FWHM..MAX_FWHM).contains(&s.fwhm)
                })
                .map(|s| s.fwhm),
        );

        if fwhms.len() < min_stars {
            tracing::debug!(
                "Insufficient stars for FWHM estimation: {} < {}, using fallback {:.1}",
                fwhms.len(),
                min_stars,
                fallback
            );
            return FwhmSource::Configured(fallback);
        }

        let FwhmSpread { median, sigma } = FwhmSpread::of(fwhms, deviations);
        let threshold = FWHM_OUTLIER_SIGMA * sigma;
        let count_before = fwhms.len();
        fwhms.retain(|&f| (f - median).abs() <= threshold);

        if fwhms.len() < min_stars {
            tracing::debug!(
                "Too many outliers rejected ({count_before} -> {}), using pre-rejection median {median:.2}",
                fwhms.len(),
            );
            // `median` covers the pre-rejection set, so report `count_before`, the count that
            // produced it.
            return FwhmSource::Estimated {
                fwhm: median,
                stars_used: count_before,
            };
        }

        let final_median = statistics::median_mut(fwhms);
        tracing::info!(
            "Estimated FWHM: {final_median:.2} pixels from {} stars",
            fwhms.len()
        );

        FwhmSource::Estimated {
            fwhm: final_median,
            stars_used: fwhms.len(),
        }
    }
}

#[cfg(test)]
mod tests;
