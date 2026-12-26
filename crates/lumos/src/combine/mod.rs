//! Statistical per-pixel frame combination.

pub(crate) mod combined;
pub(crate) mod combiner;
pub(crate) mod effective_gain;
pub(crate) mod error;
pub(crate) mod frame_read;
pub(crate) mod measured_set;
pub(crate) mod normalization;
pub(crate) mod pixel_coverage;
pub(crate) mod pixel_samples;
pub(crate) mod planned_combine;
pub(crate) mod reducer;
pub(crate) mod rejection;
pub(crate) mod sample_lanes;
pub(crate) mod stack_config;
pub(crate) mod stack_frame;
pub(crate) mod stored_set;

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
