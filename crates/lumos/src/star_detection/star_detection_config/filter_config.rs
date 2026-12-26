//! Final quality and duplicate-filtering settings.

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;

/// Configuration for final star-quality filtering and duplicate removal.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterConfig {
    pub min_snr: f32,
    /// The least the eccentricity cut can be, whatever the frame: 0.866 is an axis ratio of ½.
    pub eccentricity_floor: f32,
    /// How far above the median eccentricity a star may lie, in the robust σ of the brightest half's
    /// eccentricities, where that passes `eccentricity_floor`: a trailed light elongates every star
    /// alike. `None` cuts at the floor.
    pub max_eccentricity_deviation: Option<f32>,
    pub max_sharpness: f32,
    /// Maximum accepted absolute roundness, on both DAOFIND metrics. Each lies in `[−2, 2]`, so 2
    /// keeps every shape. Both tell elongation too, so the default is DAOFIND's ±1.
    pub max_roundness: f32,
    /// How far above the median FWHM a star may lie, in the robust σ of the brightest half's
    /// FWHMs, from their MAD, or `None` to keep every FWHM.
    pub max_fwhm_deviation: Option<f32>,
    /// Minimum retained separation between duplicate stars in pixels.
    pub duplicate_min_separation: f32,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            min_snr: 10.0,
            eccentricity_floor: 0.866,
            max_eccentricity_deviation: Some(3.0),
            max_sharpness: 0.7,
            max_roundness: 1.0,
            max_fwhm_deviation: Some(3.0),
            duplicate_min_separation: 8.0,
        }
    }
}

impl FilterConfig {
    pub(super) fn validate(&self) -> Result<(), InvalidConfigField> {
        ConfigField::new("min_snr", self.min_snr)
            .finite_and("finite and positive", |value| value > 0.0)?;
        ConfigField::new("eccentricity_floor", self.eccentricity_floor)
            .finite_and("finite and in [0, 1]", |value| (0.0..=1.0).contains(&value))?;
        if let Some(deviation) = self.max_eccentricity_deviation {
            ConfigField::new("max_eccentricity_deviation", deviation)
                .finite_and("finite and positive", |value| value > 0.0)?;
        }
        ConfigField::new("max_sharpness", self.max_sharpness)
            .finite_and("finite and in (0, 1]", |value| value > 0.0 && value <= 1.0)?;
        ConfigField::new("max_roundness", self.max_roundness)
            .finite_and("finite and in (0, 2]", |value| value > 0.0 && value <= 2.0)?;
        if let Some(deviation) = self.max_fwhm_deviation {
            ConfigField::new("max_fwhm_deviation", deviation)
                .finite_and("finite and positive", |value| value > 0.0)?;
        }
        ConfigField::new("duplicate_min_separation", self.duplicate_min_separation)
            .finite_and("finite and non-negative", |value| value >= 0.0)?;
        Ok(())
    }
}
