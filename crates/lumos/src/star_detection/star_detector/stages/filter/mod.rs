//! Star filtering stage: quality filters, duplicate removal and flux sort.

use crate::math::statistics;
use crate::star_detection::resources::DetectionResources;
use crate::star_detection::star::Star;
use crate::star_detection::star_detection_config::filter_config::FilterConfig;
use crate::star_detection::star_detector::detection_result::QualityFilterDiagnostics;

/// Result of the filter stage: the surviving stars plus rejection statistics.
#[derive(Debug)]
pub(crate) struct FilterOutcome {
    pub(crate) stars: Vec<Star>,
    pub(crate) diagnostics: QualityFilterDiagnostics,
}

/// Why a star fails the quality filter, by the test that caught it, in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilterRejection {
    LowSnr,
    CosmicRay,
    NotRound,
}

impl FilterRejection {
    /// The first quality test `star` fails under `config`, or `None` when it passes them all.
    ///
    /// The one statement of the per-star criteria, shared by the filter stage and FWHM estimation.
    /// A saturated star is kept, flagged: its position still registers a frame, and every measure
    /// of its shape leaves it out. Its sharpness counts, as a clip lowers a star's and not a cosmic
    /// ray's, a single pixel's.
    pub(crate) fn of(star: &Star, config: &FilterConfig) -> Option<Self> {
        if star.snr < config.min_snr {
            Some(Self::LowSnr)
        } else if star.is_cosmic_ray(config.max_sharpness) {
            Some(Self::CosmicRay)
        } else if !star.saturated && !star.is_round(config.max_roundness) {
            Some(Self::NotRound)
        } else {
            None
        }
    }
}

impl FilterOutcome {
    /// Filter stars by quality metrics, remove duplicates and sort by flux, in the scratch of
    /// `resources`.
    pub(crate) fn from_stars(
        mut stars: Vec<Star>,
        config: &FilterConfig,
        resources: &mut DetectionResources,
    ) -> Self {
        let DetectionResources {
            values,
            deviations,
            duplicates,
            ..
        } = resources;
        let mut diagnostics = QualityFilterDiagnostics::default();

        stars.retain(|star| {
            let Some(rejection) = FilterRejection::of(star, config) else {
                return true;
            };
            *match rejection {
                FilterRejection::LowSnr => &mut diagnostics.low_snr,
                FilterRejection::CosmicRay => &mut diagnostics.cosmic_rays,
                FilterRejection::NotRound => &mut diagnostics.roundness,
            } += 1;
            false
        });

        sort_by_flux(&mut stars);

        let mut scratch = ShapeScratch { values, deviations };
        diagnostics.high_eccentricity = filter_eccentric(&mut stars, config, &mut scratch);
        if let Some(max_deviation) = config.max_fwhm_deviation {
            diagnostics.fwhm_outliers =
                filter_fwhm_outliers(&mut stars, max_deviation, &mut scratch);
        }

        diagnostics.duplicates = duplicates.remove(&mut stars, config.duplicate_min_separation);

        Self { stars, diagnostics }
    }
}

/// Sort stars by flux, brightest first. A measurement keeps only stars of finite flux.
pub(super) fn sort_by_flux(stars: &mut [Star]) {
    debug_assert!(stars.iter().all(|star| star.flux.is_finite()));
    stars.sort_by(|a, b| b.flux.total_cmp(&a.flux));
}

/// The scratch a shape clip sorts in: the values, and their deviations.
#[derive(Debug)]
pub(super) struct ShapeScratch<'a> {
    pub(super) values: &'a mut Vec<f32>,
    pub(super) deviations: &'a mut Vec<f32>,
}

/// The median and σ of a shape over a frame's stars.
#[derive(Debug, Clone, Copy)]
struct ShapeSpread {
    median: f32,
    sigma: f32,
}

impl ShapeScratch<'_> {
    /// The spread of `shape` over the brighter half of the unsaturated `stars`, at least five, the
    /// brightest first; `None` with fewer. A clipped core widens a star, which says nothing of the
    /// seeing or the tracking. σ is from the MAD, floored at `floor_fraction` of the median.
    fn spread(
        &mut self,
        stars: &[Star],
        shape: fn(&Star) -> f32,
        floor_fraction: f32,
    ) -> Option<ShapeSpread> {
        let Self { values, deviations } = self;
        let unsaturated = || stars.iter().filter(|star| !star.saturated);
        let count = unsaturated().count();
        if count < 5 {
            return None;
        }
        values.clear();
        values.extend(unsaturated().take((count / 2).max(5)).map(shape));
        let median = statistics::median_mut(values);
        let mad = statistics::mad_with_scratch(values, median, deviations);
        Some(ShapeSpread {
            median,
            sigma: statistics::sigma_of_mad(
                statistics::mad_floored(mad, median, floor_fraction),
                values.len(),
            ),
        })
    }
}

/// The floor of an FWHM clip's MAD, as a fraction of the median, so a near-uniform field (MAD ≈ 0)
/// keeps a nonzero threshold.
const FWHM_MAD_FLOOR_FRACTION: f32 = 0.1;

/// The most the eccentricity cut can be raised to: an axis ratio of 0.31, past which a source is a
/// trail whatever the frame's stars.
const ECCENTRICITY_CUT_MAX: f32 = 0.95;

/// Remove the unsaturated stars more eccentric than the frame's own stars allow, from `stars`, the
/// brightest first, and return their count: over the config's deviation in σ above the brighter
/// half's median, σ from their MAD, that bound at most [`ECCENTRICITY_CUT_MAX`], and never under
/// the config's floor.
///
/// The cut follows the frame because trailing and optics elongate its stars alike: an absolute one
/// leaves a trailed light the stars whose noise made them look round, others in every frame.
pub(super) fn filter_eccentric(
    stars: &mut Vec<Star>,
    config: &FilterConfig,
    scratch: &mut ShapeScratch<'_>,
) -> usize {
    let mut cut = config.eccentricity_floor;
    if let Some(deviation) = config.max_eccentricity_deviation
        && let Some(ShapeSpread { median, sigma }) =
            scratch.spread(stars, |star| star.eccentricity, 0.0)
    {
        cut = cut.max((median + deviation * sigma).min(ECCENTRICITY_CUT_MAX));
    }
    let before_count = stars.len();
    stars.retain(|star| star.saturated || star.eccentricity <= cut);
    before_count - stars.len()
}

/// Remove the unsaturated stars whose FWHM lies over `max_deviation` σ above the brighter half's
/// median, σ from their MAD, floored at [`FWHM_MAD_FLOOR_FRACTION`].
fn filter_fwhm_outliers(
    stars: &mut Vec<Star>,
    max_deviation: f32,
    scratch: &mut ShapeScratch<'_>,
) -> usize {
    debug_assert!(
        max_deviation > 0.0,
        "validated positive; `None` skips the call"
    );
    let Some(ShapeSpread { median, sigma }) =
        scratch.spread(stars, |star| star.fwhm, FWHM_MAD_FLOOR_FRACTION)
    else {
        return 0;
    };
    let max_fwhm = median + max_deviation * sigma;

    let before_count = stars.len();
    stars.retain(|s| s.saturated || s.fwhm <= max_fwhm);
    before_count - stars.len()
}

#[cfg(feature = "internals")]
pub(crate) mod bench;

#[cfg(test)]
mod tests;
