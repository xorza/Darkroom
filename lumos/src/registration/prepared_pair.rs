//! [`PreparedPair`]: a target's catalog checked and prepared beside the reference's, and the pair's
//! registration.

use std::time::Instant;

use crate::math::statistics;
use crate::registration::error::{RegistrationCatalog, RegistrationError};
use crate::registration::final_fit::fit_catalogs::FitCatalogs;
use crate::registration::kd_tree::KdTree;
use crate::registration::model_search::ModelSearch;
use crate::registration::point_pairs::PointPairs;
use crate::registration::ransac::RansacEstimator;
use crate::registration::reference_catalog::{self, ReferenceCatalog};
use crate::registration::registration_result::RegistrationResult;
use crate::registration::triangle::voting::PointMatch;
use crate::registration::tuning;
use crate::star_detection::star::Star;

/// A target checked against the reference's configuration and prepared beside the reference: the
/// noise scale RANSAC scores at, the catalogs the final fit reads, and the target's brightest
/// stars as a tree for triangle matching.
#[derive(Debug)]
pub(super) struct PreparedPair<'a> {
    reference: &'a ReferenceCatalog<'a>,
    max_sigma: f64,
    catalogs: FitCatalogs,
    target: KdTree,
}

impl<'a> PreparedPair<'a> {
    /// `target` prepared beside `reference`.
    ///
    /// # Errors
    ///
    /// A star registration cannot read, or a catalog below the star gates.
    pub(super) fn new(
        reference: &'a ReferenceCatalog<'a>,
        target: &[Star],
    ) -> Result<Self, RegistrationError> {
        let target_tree = reference_catalog::check_catalog(
            reference.config(),
            target,
            RegistrationCatalog::Target,
        )?;
        Ok(Self {
            reference,
            max_sigma: tuning::max_sigma_from_fwhm(median_fwhm(reference.stars(), target)),
            catalogs: FitCatalogs::new(reference.stars(), target),
            target: target_tree,
        })
    }

    pub(super) fn matches(&self) -> Vec<PointMatch> {
        self.reference.config().matching.triangle.match_trees(
            self.reference.brightest(),
            &self.target,
            self.max_sigma,
        )
    }

    /// The model search over `matches`: RANSAC on their positions, then the final fit.
    pub(super) fn search(&self, matches: &[PointMatch]) -> ModelSearch<'_> {
        let config = self.reference.config();
        ModelSearch {
            pairs: PointPairs::from_matches(
                matches,
                self.reference.brightest().points(),
                self.target.points(),
            ),
            confidences: matches.iter().map(|m| m.confidence).collect(),
            catalogs: &self.catalogs,
            ransac: RansacEstimator::new(config.ransac, self.max_sigma),
            recovery_radius: tuning::recovery_radius(self.max_sigma),
            min_matches: config.matching.min_matches,
            max_rms_error_px: config.max_rms_error_px,
        }
    }

    /// The pair registered: matched, fitted by the configured model, and held to the RMS gate.
    ///
    /// # Errors
    ///
    /// Too few matches, every model's failure, or a fit past the RMS gate.
    pub(super) fn register(&self) -> Result<RegistrationResult, RegistrationError> {
        let config = self.reference.config();
        let start = Instant::now();
        let matches = self.matches();
        tracing::debug!(
            triangle_ms = start.elapsed().as_secs_f64() * 1000.0,
            match_count = matches.len(),
            "Triangle matching complete"
        );
        if matches.len() < config.matching.min_matches {
            return Err(RegistrationError::NoMatchingPatterns {
                found: matches.len(),
                required: config.matching.min_matches,
            });
        }
        let fit = self
            .search(&matches)
            .fit(config.model, self.reference.origin())?;
        tracing::debug!(
            register_ms = start.elapsed().as_secs_f64() * 1000.0,
            "Registration complete"
        );
        let rms_error_px = fit.result.rms_error_px();
        if rms_error_px > config.max_rms_error_px {
            return Err(RegistrationError::AccuracyTooLow {
                rms_error: rms_error_px,
                max_allowed: config.max_rms_error_px,
            });
        }
        Ok(fit.result)
    }
}

/// The median FWHM over both catalogs' unsaturated stars, whose width is the seeing's; over every
/// star where all are saturated.
pub(super) fn median_fwhm(ref_stars: &[Star], target_stars: &[Star]) -> f64 {
    let stars = || ref_stars.iter().chain(target_stars);
    let mut fwhms: Vec<f32> = stars().filter(|s| !s.saturated).map(|s| s.fwhm).collect();
    if fwhms.is_empty() {
        fwhms.extend(stars().map(|s| s.fwhm));
    }
    f64::from(statistics::median_mut(&mut fwhms))
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::registration::prepared_pair::PreparedPair;

    impl PreparedPair<'_> {
        pub(crate) const fn max_sigma(&self) -> f64 {
            self.max_sigma
        }
    }
}
