//! Why a published value has no image to draw.

use common::USize2;
use lens::DisplayStretchError;
use palantir::ImageSizeError;

/// Why a preview value could not become a texture.
///
/// Terminal and stored: an entry keeps its failure rather than retrying every frame that draws it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DrawablePreviewError {
    #[error("image is {size}, past the longest texture edge")]
    EdgeTooLong { size: USize2 },
    /// The renderer refused the texture: larger than the device's maximum 2D dimension.
    #[error(transparent)]
    Register(#[from] ImageSizeError),
    /// The node's Display stretch found nothing to stretch.
    #[error("no stretched picture")]
    Stretch(#[source] DisplayStretchError),
}
