//! The per-pixel reducers: the one combined sample a pixel's samples reduce to, and the mean of
//! those a rejection keeps.

pub(crate) mod combined_sample;
pub(crate) mod lane_means;
pub(crate) mod lane_reducer;
pub(crate) mod rejected_mean;
pub(crate) mod sample_quality;
