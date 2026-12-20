//! Statistical per-pixel frame combination.

pub(crate) mod error;
pub(crate) mod frame_cache;
pub(crate) mod frame_read;
pub(crate) mod normalization;
pub(crate) mod pixel_coverage;
pub(crate) mod reducer;
pub(crate) mod rejection;
pub(crate) mod stack;
pub(crate) mod stack_config;
pub(crate) mod stack_frame;

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
