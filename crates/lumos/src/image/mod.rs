//! What an image is: the linear image the pipeline works on, the sensor mosaic it starts from,
//! and what each carries beside its samples.

pub(crate) mod cfa;
pub(crate) mod error;
pub(crate) mod flags;
pub(crate) mod flat_gain;
pub(crate) mod frame;
pub mod frame_desc;
pub(crate) mod intensity;
pub(crate) mod linear_image;
pub(crate) mod masked_plane;
pub(crate) mod metadata;
pub(crate) mod quality_map;
pub(crate) mod rgb;

/// Samples per parallel work item over a plane. Per-sample parallelism drowns a cheap per-pixel op
/// in rayon's split/join overhead; a coarse block amortizes it and lets the inner loop vectorize.
pub(crate) const SAMPLES_PER_BLOCK: usize = 8192;

#[cfg(feature = "internals")]
pub(crate) mod bench;
