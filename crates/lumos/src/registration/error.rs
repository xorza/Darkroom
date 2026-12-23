//! Why a registration found no transform.

use std::fmt;
use std::fmt::{Display, Formatter};

use glam::DVec2;

use crate::registration::transform::TransformType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationCatalog {
    Reference,
    Target,
}

impl Display for RegistrationCatalog {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reference => f.write_str("reference"),
            Self::Target => f.write_str("target"),
        }
    }
}

/// A star measurement registration reads, beside the position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarField {
    /// The FWHM, which sets the matching scale: finite.
    Fwhm,
    /// The position's measurement σ, which the final fit divides each residual by: finite and
    /// positive.
    PosSigma,
}

impl StarField {
    /// What the field must be.
    pub const fn rule(self) -> &'static str {
        match self {
            Self::Fwhm => "finite",
            Self::PosSigma => "finite and positive",
        }
    }
}

impl Display for StarField {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Fwhm => "FWHM",
            Self::PosSigma => "position σ",
        })
    }
}

/// Why RANSAC produced no model: no hypothesis gathered a minimal sample's worth of inliers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "RANSAC found no inliers (iterations: {iterations}, best inlier count: {best_inlier_count})"
)]
pub struct RansacFailure {
    pub iterations: usize,
    /// The most inliers any hypothesis gathered, below a minimal sample.
    pub best_inlier_count: usize,
}

#[derive(Debug, Clone)]
pub struct FailedModel {
    pub model: TransformType,
    pub failure: ModelFailure,
}

impl Display for FailedModel {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.model, self.failure)
    }
}

/// Why one model's fit of a pair's matches failed: the cases a model's estimate and refinement end
/// in, each also a [`RegistrationError`] when that model was the only one asked for.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ModelFailure {
    /// RANSAC found no transformation.
    #[error(transparent)]
    RansacFailed(#[from] RansacFailure),
    /// The fit, after match recovery, rests on fewer star pairs than
    /// [`min_matches`](crate::RegistrationConfig) asks for.
    #[error("too few inliers: found {found}, need {required}")]
    TooFewInliers { found: usize, required: usize },
    /// Not enough matched points are available for a stable SIP fit.
    #[error("too few points for a SIP fit: found {found}, need {required}")]
    TooFewSipPoints { found: usize, required: usize },
    /// The final fit's matched pairs do not determine the model.
    #[error("the matched pairs do not determine a {model:?} transform")]
    DegenerateFit { model: TransformType },
    /// Two unrelated fields could give as many pairs as close.
    #[error("the {pairs} matched pairs may be chance, which gives {expected:.1} on average")]
    ByChance { pairs: usize, expected: f64 },
}

impl From<ModelFailure> for RegistrationError {
    fn from(failure: ModelFailure) -> Self {
        match failure {
            ModelFailure::RansacFailed(failure) => Self::RansacFailed(failure),
            ModelFailure::TooFewInliers { found, required } => {
                Self::TooFewInliers { found, required }
            }
            ModelFailure::TooFewSipPoints { found, required } => {
                Self::TooFewSipPoints { found, required }
            }
            ModelFailure::DegenerateFit { model } => Self::DegenerateFit { model },
            ModelFailure::ByChance { pairs, expected } => Self::ByChance { pairs, expected },
        }
    }
}

/// The failures on one line, so a dropped frame's error fits a single tracing field.
fn joined(failures: &[FailedModel]) -> String {
    failures
        .iter()
        .map(FailedModel::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum RegistrationError {
    #[error("{catalog} catalog has {found} stars, and registration needs {required}")]
    TooFewStars {
        catalog: RegistrationCatalog,
        found: usize,
        required: usize,
    },
    /// Too few of a catalog's stars are unsaturated for the final fit, which reads no saturated
    /// star's position.
    #[error("{catalog} catalog has {found} unsaturated stars, and the fit needs {required}")]
    TooFewUnsaturatedStars {
        catalog: RegistrationCatalog,
        found: usize,
        required: usize,
    },
    /// A star has a non-finite position.
    #[error("{catalog} star {idx} position must be finite, got ({}, {})", pos.x, pos.y)]
    InvalidStarPos {
        catalog: RegistrationCatalog,
        idx: usize,
        pos: DVec2,
    },
    /// A star has a measurement registration cannot use: see [`StarField::rule`].
    #[error("{catalog} star {idx} {field} must be {}, got {value}", field.rule())]
    InvalidStarField {
        catalog: RegistrationCatalog,
        idx: usize,
        field: StarField,
        value: f64,
    },
    /// Triangle matching paired fewer stars than the model's minimal sample.
    #[error("too few matching star patterns between images: found {found}, need {required}")]
    NoMatchingPatterns { found: usize, required: usize },
    /// The fit, after match recovery, rests on fewer star pairs than
    /// [`min_matches`](crate::RegistrationConfig) asks for.
    #[error("too few inliers: found {found}, need {required}")]
    TooFewInliers { found: usize, required: usize },
    /// RANSAC found no transformation.
    #[error(transparent)]
    RansacFailed(#[from] RansacFailure),
    #[error("registration accuracy too low: {rms_error:.3} pixels (max: {max_allowed:.3})")]
    AccuracyTooLow { rms_error: f64, max_allowed: f64 },
    /// Not enough matched points are available for a stable SIP fit.
    #[error("too few points for a SIP fit: found {found}, need {required}")]
    TooFewSipPoints { found: usize, required: usize },
    /// The final fit's matched pairs do not determine the model.
    #[error("the matched pairs do not determine a {model:?} transform")]
    DegenerateFit { model: TransformType },
    /// Two unrelated fields could give as many pairs as close.
    #[error("the {pairs} matched pairs may be chance, which gives {expected:.1} on average")]
    ByChance { pairs: usize, expected: f64 },
    /// Every model `Auto` tries failed, each with its own reason. Distinct from a single model's
    /// error because the models fail independently: a homography that cannot be estimated says
    /// nothing about whether Euclidean could. Only reachable when *no* model produced a fit.
    #[error("no transform model fit: {}", joined(failures))]
    EveryModelFailed {
        /// Every model tried, from the fewest degrees of freedom to the most.
        failures: Vec<FailedModel>,
    },
}
