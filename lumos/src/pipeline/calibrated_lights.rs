//! [`CalibratedLights`]: raw lights and the masters that calibrate them.

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;

/// What [`AlignStackConfig::calibrate_align_stack_paths`] stacks: the camera-RAW or mosaic-FITS
/// lights, and the masters each is calibrated by.
///
/// [`AlignStackConfig::calibrate_align_stack_paths`]: crate::AlignStackConfig::calibrate_align_stack_paths
#[derive(Debug)]
pub struct CalibratedLights<'a, P> {
    pub paths: &'a [P],
    pub masters: &'a CalibrationMasters,
    /// Optional single-frame cosmic-ray rejection after calibration and before demosaic, for mono
    /// and Bayer lights; X-Trans lights are refused (see
    /// [`CosmicRayError::XTransUnsupported`](crate::CosmicRayError::XTransUnsupported)). A light
    /// already linear has no mosaic, so only this entry takes the pass.
    pub cosmic_ray: Option<&'a CosmicRayConfig>,
}

/// Copied whatever its type parameters are, as it holds references alone: a derive would ask each
/// to be `Copy`.
impl<P> Clone for CalibratedLights<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for CalibratedLights<'_, P> {}
