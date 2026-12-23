//! Connected region from segmentation and deblending.

use glam::USizeVec2;

/// A candidate source after thresholding, labeling and optional deblending.
#[derive(Debug)]
pub(crate) struct Region {
    pub(crate) peak: USizeVec2,
    pub(crate) area: usize,
}
