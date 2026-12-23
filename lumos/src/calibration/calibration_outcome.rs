//! [`CalibrationOutcome`]: what calibrating one light checked, and what it could not.

use crate::calibration::dark_scale::DarkScale;
use crate::image::cfa::per_color::PerColor;
use crate::image::metadata::dark_comparison::DarkComparison;

/// What calibrating one light compared, and what it scaled.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CalibrationOutcome {
    pub dark: DarkOutcome,
    /// Whether every additive master's sensor setting (gain, ISO, offset, binning) was compared
    /// with the light's in full: false where one side states a setting the other does not, or
    /// neither states any. A setting both state and differ on refuses the master.
    pub settings_compared: bool,
    /// Whether the flat was taken through another filter than the light, both stating one.
    pub filter_differs: bool,
    /// Whether the light's file names no color pattern, and it was taken as mono for that.
    pub pattern_inferred: bool,
    /// Whether the light is a mosaic and its bias or dark is of files that name no pattern, taken
    /// as of the light's sensor.
    pub patternless_master: bool,
    /// The share of the light's background noise variance, of each color, that the masters brought
    /// into it; `None` for a light nothing was subtracted from or divided by.
    pub masters_share: Option<PerColor<f32>>,
}

/// What became of a light's dark: what it was compared to the light on (the record the light's
/// metadata keeps too) and, for a dark that lost its bias, the factor it was scaled by.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum DarkOutcome {
    #[default]
    NoDark,
    /// A dark that still holds the bias, subtracted as it is, the exposures having matched.
    AsIs(DarkComparison),
    /// A dark that lost its bias, scaled to the light.
    Scaled {
        comparison: DarkComparison,
        scale: DarkScale,
    },
}

impl DarkOutcome {
    pub const fn comparison(&self) -> Option<DarkComparison> {
        match *self {
            Self::NoDark => None,
            Self::AsIs(comparison) | Self::Scaled { comparison, .. } => Some(comparison),
        }
    }

    /// The factor the dark was scaled by, and where it came from; `None` without a dark or for one
    /// that holds the bias.
    pub const fn scale(&self) -> Option<DarkScale> {
        match *self {
            Self::NoDark | Self::AsIs(_) => None,
            Self::Scaled { scale, .. } => Some(scale),
        }
    }
}
