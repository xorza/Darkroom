//! Why a published value has no image to draw.

use std::sync::Arc;

use common::USize2;
use lens::DisplayStretchError;
use palantir::ImageSizeError;

/// Why a preview value could not become a texture.
///
/// Terminal and stored: an entry keeps its failure rather than retrying every frame that draws it.
/// once and reported the same way from then on.
#[derive(Clone, Debug, thiserror::Error)]
pub(crate) enum DrawablePreviewError {
    /// The node published something that isn't an image, such as a number. Not a fault: the card
    /// formats it, and only a viewer tab reports it.
    #[error("value is not an image")]
    NotAnImage,
    #[error("image is {size}, past the longest texture edge")]
    EdgeTooLong { size: USize2 },
    /// The renderer refused the texture: larger than the device's maximum 2D dimension.
    #[error(transparent)]
    Register(#[from] ImageSizeError),
    /// The node's Display stretch found nothing to stretch. Shared, as this error is cloned into
    /// every viewer that reads it and lumos's own is not `Clone`.
    #[error("no stretched picture")]
    Stretch(#[source] Arc<DisplayStretchError>),
}
