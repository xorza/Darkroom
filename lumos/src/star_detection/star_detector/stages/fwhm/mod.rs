//! FWHM estimation stage: a manual value, an estimate from bright stars, or disabled.

use common::Libm;

use crate::math::statistics;
use crate::star_detection::convolution::{MAX_FWHM, MIN_FWHM};
use crate::star_detection::deblend::region::Region;
use crate::star_detection::resources::DetectionResources;
use crate::star_detection::star::Star;
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detection_config::extraction_config::ExtractionConfig;
use crate::star_detection::star_detection_config::filter_config::FilterConfig;
use crate::star_detection::star_detection_config::fwhm_config::FwhmConfig;
use crate::star_detection::star_detector::detection_result::FwhmSource;
use crate::star_detection::star_detector::stages::detect::{Candidates, DetectionInput};
use crate::star_detection::star_detector::stages::filter;
use crate::star_detection::star_detector::stages::filter::{FilterRejection, ShapeScratch};
use crate::star_detection::star_detector::stages::prepared_frame::{MeasureRequest, PreparedFrame};

/// The σ past the narrowest cluster's centre at which a star's FWHM is no part of it.
const FWHM_OUTLIER_SIGMA: f32 = 3.0;

/// The least σ a cluster is given, in ln FWHM: 2 %, what pixel phases alone spread a field's widths
/// by, so a cluster of nearly equal widths keeps its own.
const LEAST_LOG_SIGMA: f32 = 0.02;

/// The most regions an estimate measures, the brightest: the median of 1000 widths errs by
/// `1.25·σ/√1000`, 4 % of one star's scatter.
const MEASURED_REGIONS_MAX: usize = 1000;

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
        let mut candidates = Candidates::detect(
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

        // The clipped ones have no width to measure.
        let peak = |region: &Region| frame.measure[(region.peak.x, region.peak.y)];
        let regions = &mut candidates.regions;
        regions.retain(|region| !frame.saturation.get_at(region.peak));
        regions.sort_by(|a, b| peak(b).total_cmp(&peak(a)));
        regions.truncate(MEASURED_REGIONS_MAX);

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
                    min_snr: config.filter.min_snr,
                    expected_fwhm: Some(seed),
                },
                measured,
                stars,
            );
            estimator.estimate(stars, &mut ShapeScratch { values, deviations })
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
    /// The width of the frame's stars: the median FWHM of the narrowest cluster of widths among the
    /// `stars` that pass the quality filter with a plausible one ([`Self::cluster`]).
    ///
    /// Not the median of all: on a frame whose bright sources are mostly nebula knots and galaxies
    /// that is their width, which then sizes the filter, the window and the clip that drops the
    /// stars. Stars share one width, the narrowest the seeing allows, and the rest spread above it,
    /// as LSST selects its stars
    /// ([objectSizeStarSelector](https://github.com/lsst/meas_algorithms/blob/main/python/lsst/meas/algorithms/objectSizeStarSelector.py)).
    fn estimate(self, stars: &mut Vec<Star>, scratch: &mut ShapeScratch<'_>) -> FwhmSource {
        let Self {
            fwhm: fwhm_config,
            filter: filter_config,
            fallback,
        } = self;
        let min_stars = fwhm_config.min_stars;

        stars.retain(|star| {
            !star.saturated
                && FilterRejection::of(star, filter_config).is_none()
                && (MIN_FWHM..MAX_FWHM).contains(&star.fwhm)
        });
        filter::sort_by_flux(stars);
        filter::filter_eccentric(stars, filter_config, scratch);

        if stars.len() < min_stars {
            tracing::debug!(
                "Insufficient stars for FWHM estimation: {} < {}, using fallback {:.1}",
                stars.len(),
                min_stars,
                fallback
            );
            return FwhmSource::Configured(fallback);
        }

        let ShapeScratch { values, deviations } = scratch;
        values.clear();
        values.extend(stars.iter().map(|star| star.fwhm));
        values.sort_by(f32::total_cmp);
        let cluster = Self::cluster(values, min_stars, deviations);
        let stars_used = cluster.len();
        let fwhm = statistics::median_mut(cluster);
        tracing::info!("Estimated FWHM: {fwhm:.2} pixels from {stars_used} stars");
        FwhmSource::Estimated { fwhm, stars_used }
    }

    /// The narrowest cluster of `widths`, ascending: those within [`FWHM_OUTLIER_SIGMA`] σ of the
    /// median of the shortest interval that holds a quarter of them, and at least `min_stars`.
    /// Intervals and σ are of ln FWHM, as seeing and blending scale a width. σ is the spread of the
    /// widths below that median, which nothing but stars sets, from their MAD.
    ///
    /// A quarter, so stars that are a quarter of the sources are found where the others spread at
    /// least as much further as they are more. Refused: the half-sample mode, whose first interval
    /// holds half of the sources, which fewer stars than that never fill.
    fn cluster<'w>(
        widths: &'w mut [f32],
        min_stars: usize,
        deviations: &mut Vec<f32>,
    ) -> &'w mut [f32] {
        let held = widths.len().div_ceil(4).max(min_stars);
        let first = (0..=widths.len() - held)
            .min_by(|&a, &b| {
                let span = |at: usize| widths[at + held - 1] / widths[at];
                span(a).total_cmp(&span(b))
            })
            .expect("at least `min_stars` widths");
        let centre = widths[first + (held - 1) / 2];
        let below = widths.partition_point(|&width| width <= centre);
        deviations.clear();
        deviations.extend(
            widths[..below]
                .iter()
                .map(|width| (centre / width).libm_ln()),
        );
        let mad = statistics::median_mut(deviations);
        let sigma = statistics::sigma_of_mad(mad, below).max(LEAST_LOG_SIGMA);
        let reach = (FWHM_OUTLIER_SIGMA * sigma).libm_exp();
        let from = widths.partition_point(|&width| width < centre / reach);
        let to = widths.partition_point(|&width| width <= centre * reach);
        &mut widths[from..to]
    }
}

#[cfg(test)]
mod tests;
