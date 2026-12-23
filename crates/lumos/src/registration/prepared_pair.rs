//! [`PreparedPair`]: a target's catalog checked and prepared beside the reference's, and the pair's
//! registration.

use std::time::Instant;

use crate::registration::error::{RegistrationCatalog, RegistrationError};
use crate::registration::final_fit::fit_catalogs::FitCatalogs;
use crate::registration::kd_tree::KdTree;
use crate::registration::model_search::ModelSearch;
use crate::registration::point_pairs::PointPairs;
use crate::registration::ransac::RansacEstimator;
use crate::registration::reference_catalog::{self, ReferenceCatalog};
use crate::registration::registration_result::RegistrationResult;
use crate::registration::triangle::reference_pattern::ReferencePattern;
use crate::registration::triangle::voting::PointMatch;
use crate::registration::tuning;
use crate::star_detection::star::Star;

/// A target checked against the reference's configuration and prepared beside the reference: the
/// noise scale RANSAC scores at, the catalogs the final fit reads, and the brightest stars of both
/// that triangle matching reads, equally many of each: a shallow frame's few stars are among the
/// brightest of a deep one, whose triangles over more stars would be others.
#[derive(Debug)]
pub(super) struct PreparedPair<'a> {
    reference: &'a ReferenceCatalog<'a>,
    max_sigma: f64,
    catalogs: FitCatalogs,
    target: KdTree,
    /// The reference's pattern over as many stars as the target has, when it has fewer than the
    /// catalog's own pattern.
    shallow: Option<ReferencePattern>,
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
        reference_catalog::check_stars(reference.config(), target, RegistrationCatalog::Target)?;
        let deep = reference.pattern().stars().len();
        let count = deep.min(target.len());
        Ok(Self {
            reference,
            max_sigma: tuning::max_sigma_from_fwhm(tuning::median_fwhm(
                reference.stars().iter().chain(target),
            )),
            catalogs: FitCatalogs::new(reference.stars(), target),
            target: reference_catalog::brightest(target, count),
            shallow: (count < deep).then(|| reference.shallow_pattern(count)),
        })
    }

    /// The reference's pattern of as many stars as [`Self::target`] holds.
    fn pattern(&self) -> &ReferencePattern {
        self.shallow
            .as_ref()
            .unwrap_or_else(|| self.reference.pattern())
    }

    pub(super) fn matches(&self) -> Vec<PointMatch> {
        self.pattern().matches(
            &self.target,
            self.max_sigma,
            &self.reference.config().matching.triangle,
        )
    }

    /// The model search over `matches`: RANSAC on their positions, then the final fit.
    pub(super) fn search(&self, matches: &[PointMatch]) -> ModelSearch<'_> {
        let config = self.reference.config();
        ModelSearch {
            pairs: PointPairs::from_matches(
                matches,
                self.pattern().stars().points(),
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
        // RANSAC's minimal sample alone: the final fit finds the pairs triangles missed over the
        // full catalogs, and is held to `min_matches` there.
        let required = config.model.most_general().min_points();
        if matches.len() < required {
            return Err(RegistrationError::NoMatchingPatterns {
                found: matches.len(),
                required,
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

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::registration::prepared_pair::PreparedPair;

    impl PreparedPair<'_> {
        pub(crate) const fn max_sigma(&self) -> f64 {
            self.max_sigma
        }
    }
}
