//! [`PreparedLight`]: a light ready for its stars to be detected.

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;

/// A linear light in RAM, and what its calibration checked when the run calibrated it.
#[derive(Debug)]
pub(super) struct PreparedLight {
    pub(super) loaded: Loaded<LinearImage>,
    pub(super) calibration: Option<CalibrationOutcome>,
}

impl PreparedLight {
    /// A light no decode cache keeps planes of.
    pub(super) const fn unkept(
        image: LinearImage,
        calibration: Option<CalibrationOutcome>,
    ) -> Self {
        Self {
            loaded: Loaded { image, kept: None },
            calibration,
        }
    }
}
