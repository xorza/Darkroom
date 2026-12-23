//! [`DetectedLight`]: a light and all that was learned of it, moving through the run together.

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::frame::admitted::Admitted;
use crate::image::cfa::mosaic_plane::MosaicPlane;
use crate::ingest::parked_image::ParkedImage;
use crate::star_detection::star::Star;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// One light and all that was learned of it: `I` holds its pixels, in hand as they are detected,
/// beside the planes a decode cache keeps, and then wherever the tier parks them.
#[derive(Debug)]
pub(super) struct DetectedLight<I = ParkedImage> {
    pub(super) image: I,
    pub(super) stars: Vec<Star>,
    pub(super) admitted: Admitted,
    /// The detection funnel, which goes to the caller.
    pub(super) detection: DetectionDiagnostics,
    /// What the light's calibration checked, for one the run calibrated.
    pub(super) calibration: Option<CalibrationOutcome>,
    /// The mosaic it was demosaiced from, where the run drizzles it.
    pub(super) mosaic: Option<ParkedImage<MosaicPlane>>,
}

impl<I> DetectedLight<I> {
    /// The light with its pixels where `place` puts them.
    pub(super) fn try_map<J, E>(
        self,
        place: impl FnOnce(I) -> Result<J, E>,
    ) -> Result<DetectedLight<J>, E> {
        let Self {
            image,
            stars,
            admitted,
            detection,
            calibration,
            mosaic,
        } = self;
        Ok(DetectedLight {
            image: place(image)?,
            stars,
            admitted,
            detection,
            calibration,
            mosaic,
        })
    }
}
