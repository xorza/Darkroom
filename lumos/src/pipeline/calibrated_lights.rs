//! [`CalibratedLights`]: raw lights and the masters that calibrate them.

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;

/// What [`AlignStackConfig::calibrate_align_stack_paths`] stacks: the camera-RAW or mosaic-FITS
/// lights, a group for each set of masters, as each night has its own flats. The lights are
/// numbered in the order the groups list them.
///
/// [`AlignStackConfig::calibrate_align_stack_paths`]: crate::AlignStackConfig::calibrate_align_stack_paths
#[derive(Debug)]
pub struct CalibratedLights<'a, P> {
    pub groups: &'a [LightGroup<'a, P>],
    /// Optional single-frame cosmic-ray rejection after calibration and before demosaic, for mono
    /// and Bayer lights; X-Trans lights are refused (see
    /// [`CosmicRayError::XTransUnsupported`](crate::CosmicRayError::XTransUnsupported)). A light
    /// already linear has no mosaic, so only this entry takes the pass.
    pub cosmic_ray: Option<&'a CosmicRayConfig>,
}

/// Lights calibrated by one set of masters.
#[derive(Debug)]
pub struct LightGroup<'a, P> {
    pub paths: &'a [P],
    pub masters: &'a CalibrationMasters,
}

/// Copied whatever its type parameters are, as it holds references alone: a derive would ask each
/// to be `Copy`.
impl<P> Clone for CalibratedLights<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for CalibratedLights<'_, P> {}

/// Copied for the reason [`CalibratedLights`] is.
impl<P> Clone for LightGroup<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for LightGroup<'_, P> {}
