//! [`MosaicNoise`]: the white noise of each color of the mosaic a frame was demosaiced from.

use serde::{Deserialize, Serialize};

use crate::image::metadata::bg_split::BgSplit;

/// The white noise of each color of the mosaic a frame was demosaiced from, measured before
/// interpolation correlated neighbouring pixels, which makes a demosaiced frame read less noise
/// than its sensor has. PixInsight's Debayer measures its noise estimates at the same point.
///
/// Slot `c` is color `c` of the pattern, channel `c` of the demosaiced frame. The values are in
/// the samples' own units and the sensor's balance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MosaicNoise {
    /// Each color's white-noise variance where no flat amplified it, over the photosites no flag
    /// names, split by how a flat amplified it.
    pub bg: [BgSplit; 3],
    /// The level `bg` was measured at.
    pub sky: [f32; 3],
    /// The mosaic's quantization σ, the floor of every color's noise.
    pub quantization_sigma: Option<f32>,
    /// The share of the photosites each color holds, by which a sum over the demosaiced channel
    /// averages fewer samples than it has pixels.
    pub photosite_shares: [f32; 3],
}
