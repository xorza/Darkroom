//! Centroid and metric measurement settings.
//!
//! How to centroid, how to take a local background, and the electrons a unit of the samples holds.

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;

/// Method for computing sub-pixel centroids.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum CentroidMethod {
    /// The Gaussian-windowed centroid, iterated to convergence. Within a tenth of the least error
    /// the photon noise allows up to an SNR of 50, and the least pulled by neighbours and sky
    /// gradients; the default.
    #[default]
    WeightedMoments,

    /// 2D Gaussian profile fitting via Levenberg-Marquardt optimization, some 10 to 20 times slower
    /// than `WeightedMoments`. At the photon noise's own limit for a bright isolated star whose
    /// profile is Gaussian, on a frame of known gain.
    GaussianFit,

    /// 2D Moffat profile fitting, at the cost of `GaussianFit`: the better model for atmospheric
    /// seeing, whose wings also reach a neighbour's light further. `beta` sets the wing slope: 2.5
    /// typical for ground-based, 4.5 for space-based.
    MoffatFit {
        /// Power law slope controlling wing falloff. Typical range: 2.0-5.0.
        /// Lower values = more extended wings.
        beta: f32,
    },
}

impl CentroidMethod {
    pub(super) fn validate(self) -> Result<(), InvalidConfigField> {
        if let Self::MoffatFit { beta } = self {
            // At β ≤ 1 the profile's flux diverges: no PSF has it.
            ConfigField::new("Moffat beta", beta).finite_and("finite and in (1, 10]", |value| {
                value > 1.0 && value <= 10.0
            })?;
        }
        Ok(())
    }
}

/// Method for computing local background during centroid refinement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LocalBgMethod {
    /// Use the global background map (default, fastest).
    #[default]
    GlobalMap,
    /// Compute local background using an annulus around the star, from where a β = 2.5 Moffat of
    /// the expected FWHM holds 99% of its flux, out by a stamp radius. More accurate in regions
    /// with variable nebulosity.
    LocalAnnulus,
}

/// Configuration for centroid refinement and metric measurement.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasurementConfig {
    pub centroid_method: CentroidMethod,
    pub local_bg: LocalBgMethod,
    /// Electrons per normalized unit of the samples, for the photon noise of the star's own light
    /// in the SNR, the position σ and the fit weights. A pixel value of `1.0` holds this many
    /// electrons: a physical gain converts as `electrons_per_adu · adu_per_normalized_unit`. `None`
    /// takes the gain the frame states, and with none the measured background's noise alone. The
    /// read noise is not given apart: the background's σ, measured on the frame, already holds it,
    /// and Merline & Howell add it to the sky's shot noise, never to a measured σ.
    pub electrons_per_unit: Option<f32>,
}

impl Default for MeasurementConfig {
    fn default() -> Self {
        Self {
            centroid_method: CentroidMethod::WeightedMoments,
            local_bg: LocalBgMethod::GlobalMap,
            electrons_per_unit: None,
        }
    }
}

impl MeasurementConfig {
    pub(super) fn validate(&self) -> Result<(), InvalidConfigField> {
        self.centroid_method.validate()?;
        if let Some(electrons) = self.electrons_per_unit {
            ConfigField::new("electrons_per_unit", electrons)
                .finite_and("finite and positive", |value| value > 0.0)?;
        }
        Ok(())
    }
}
