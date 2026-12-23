//! [`PreparedLight`]: a light ready for its stars to be detected.

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::image::cfa::mosaic_plane::MosaicPlane;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::ingest::parked_image::ParkedImage;

/// A linear light in RAM, and what its calibration checked when the run calibrated it.
#[derive(Debug)]
pub(super) struct PreparedLight {
    pub(super) loaded: Loaded<LinearImage>,
    pub(super) calibration: Option<CalibrationOutcome>,
    /// The mosaic it was demosaiced from, where the run drizzles it.
    pub(super) mosaic: Option<ParkedImage<MosaicPlane>>,
}

impl PreparedLight {
    /// A light as it was read, `loaded`.
    pub(super) const fn read(loaded: Loaded<LinearImage>) -> Self {
        Self {
            loaded,
            calibration: None,
            mosaic: None,
        }
    }
}
