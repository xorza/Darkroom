//! Run the display/processing ops on the crate's planar [`crate::LinearImage`] — one
//! `Buffer2<f32>` per channel, the same storage stacking and star detection use.
//!
//! Image mutators drop quantization σ and mosaic noise metadata because the transformed samples
//! no longer have those properties.
//!
//! A convention rather than a trait, deliberately. A trait would turn nine inherent `apply`
//! methods into trait methods, so every downstream call site would need it in scope, to save the
//! one-line prologue and express a composability nothing uses — `lens` drives each op from its own
//! node with its own deserialized config type. `NeutralizeBg` takes no parameters and so has no
//! `validate` to call; that is the contract met, not skipped.
//!
//! The two `ml`-gated ops (`MlDenoise`, `RemoveStars`) hold the `OnnxModel` their caller loaded,
//! so they `apply` through `&mut self`. A run of one lasts up to a minute, so they also take a
//! `CancelToken`. They report `MlError`: a model that does not run, an image smaller than one
//! tile or a cancel are no config range that `InvalidConfigField` describes (it covers only the
//! tiling config).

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
