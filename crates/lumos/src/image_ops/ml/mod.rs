//! ML-based filters via an ONNX Runtime backend (`ort`), gated behind the `ml` feature.
//!
//! These wrap a pre-trained convolutional network that the **caller supplies**; lumos bundles **no
//! model weights**. The best astro star-removal and denoise models (`StarNet2`, the `XTerminator`
//! suite) are proprietary and non-redistributable, so the user points the backend at their own
//! legally obtained `.onnx` file.
//!
//! The filters are [`remove_stars`] (StarNet-style) and [`ml_denoise`] (DeepSNR-style), both on
//! the shared [`backend`], each a config type with an `apply` as in [`crate::image_ops`].

pub(crate) mod backend;
pub(crate) mod ml_denoise;
pub(crate) mod onnx_runtime;
pub(crate) mod remove_stars;

#[cfg(test)]
mod tests;
