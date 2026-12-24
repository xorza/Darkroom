//! [`DetectionResult`]: the stars a detection found, and what each of its stages decided.

use serde::{Deserialize, Serialize};

use crate::star_detection::star::Star;

/// Result of star detection with diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectionResult {
    pub stars: Vec<Star>,
    pub diagnostics: DetectionDiagnostics,
}

/// Rejection counts produced by the quality-filtering stage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualityFilterDiagnostics {
    pub low_snr: usize,
    pub high_eccentricity: usize,
    pub cosmic_rays: usize,
    pub roundness: usize,
    pub fwhm_outliers: usize,
    pub duplicates: usize,
}

/// Diagnostic information from star detection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DetectionDiagnostics {
    pub pixels_above_threshold: usize,
    pub connected_components: usize,
    pub candidates_after_filtering: usize,
    pub deblended_components: usize,
    pub stars_after_centroid: usize,
    /// Rejections produced by the quality-filtering stage.
    pub quality_filter: QualityFilterDiagnostics,
    /// Median FWHM of the unsaturated stars in pixels, `None` where none was detected or their median
    /// is narrower than a pixel.
    pub median_fwhm: Option<f32>,
    /// Median eccentricity of the detected stars, `None` when none was detected: a round star reads
    /// near 0, and a light whose guiding or optics elongated every star reads high.
    pub median_eccentricity: Option<f32>,
    /// Median SNR of the detected stars, `None` when none was detected.
    pub median_snr: Option<f32>,
    /// Where the matched filter's FWHM came from.
    pub fwhm: FwhmSource,
}

/// Where the FWHM the detector ran with came from: one of the three states the matched-filter
/// stage can end in, so no combination of an `f32`, a count and a flag can contradict them.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum FwhmSource {
    /// Matched filtering was off: auto-estimation disabled and no configured FWHM.
    #[default]
    Disabled,
    /// Taken from configuration, or from the `Auto` fallback when too few stars passed to
    /// estimate one. Nothing was measured from this frame.
    Configured(f32),
    /// Measured from this frame's own stars.
    Estimated {
        fwhm: f32,
        /// Stars that contributed to the estimate; always non-zero.
        stars_used: usize,
    },
}

impl FwhmSource {
    /// The FWHM the detector ran with, or `None` when matched filtering was off.
    pub const fn value(&self) -> Option<f32> {
        match self {
            Self::Disabled => None,
            Self::Configured(fwhm) | Self::Estimated { fwhm, .. } => Some(*fwhm),
        }
    }
}
