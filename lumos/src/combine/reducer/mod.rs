//! The per-pixel reducers: the samples gathered at a pixel, with their weights and noise, the one
//! combined sample they reduce to, and the mean of those a rejection keeps.

pub(crate) mod combined_sample;
pub(crate) mod lane_means;
pub(crate) mod lane_reducer;
pub(crate) mod pixel_samples;
pub(crate) mod rejected_mean;
pub(crate) mod sample_lanes;
pub(crate) mod sample_quality;
