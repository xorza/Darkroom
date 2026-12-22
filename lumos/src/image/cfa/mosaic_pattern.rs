//! [`MosaicPattern`]: the color each photosite of a mosaic samples.

use glam::USizeVec2;

use crate::image::cfa::cfa_color::CfaColor;

/// A filter array, repeated over the whole sensor.
pub(crate) trait MosaicPattern: Copy + Sync {
    fn color_at(&self, pos: USizeVec2) -> CfaColor;
}
