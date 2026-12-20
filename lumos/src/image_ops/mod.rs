//! Runs the display/processing ops on the crate's planar [`crate::LinearImage`], one
//! `Buffer2<f32>` per channel.
//!
//! Image mutators drop quantization σ and mosaic noise metadata because the transformed samples
//! no longer have those properties.
//!
//! The ops share a convention rather than a trait: a trait would turn nine inherent `apply`
//! methods into trait methods needing it in scope at every call site, to express a composability
//! nothing uses, as `lens` drives each op from its own node. `NeutralizeBg` takes no parameters
//! and so has no `validate` to call.
//!
//! The two `ml`-gated ops (`MlDenoise`, `RemoveStars`) hold the `OnnxModel` their caller loaded,
//! so they `apply` through `&mut self`. A run lasts up to a minute, so they also take a
//! `CancelToken`. They report `MlError`, as a model that does not run, an image smaller than one
//! tile or a cancel is no config range that `InvalidConfigField` describes.

pub(crate) mod color_calibration;
pub(crate) mod denoise;
pub(crate) mod error;
pub(crate) mod extract_bg;
pub(crate) mod hdr;
pub(crate) mod local_contrast;
#[cfg(feature = "ml")]
pub(crate) mod ml;
pub(crate) mod stretch;

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
