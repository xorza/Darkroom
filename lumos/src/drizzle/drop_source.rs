//! [`DropSource`]: a frame of a stack waiting for its drizzle.

use crate::image::cfa::mosaic_plane::MosaicPlane;
use crate::ingest::parked_image::ParkedImage;

/// A frame as it came to its stack's warp, kept for the drizzle after that stack: linear, or the
/// mosaic it was demosaiced from.
#[derive(Debug)]
pub(crate) enum DropSource {
    Linear(ParkedImage),
    Mosaic(ParkedImage<MosaicPlane>),
}
