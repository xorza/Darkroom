//! `atomic` benchmarks time a scalar or SIMD kernel on one row or a 512 × 512 warp tile.
//! `integration` measures a public call on the standard frame, including allocation and GPU
//! transfers.
//!
//! Filter `<kind>/<group>/<backend>/<rest…>` by `'/cpu/'` to avoid opening a GPU. Each case builds
//! only its own seeded inputs and reports pixels and input bytes.

pub(crate) mod fixture;
pub(crate) mod scene;

use criterion::Criterion;

use crate::bench::fixture::Backends;
use crate::codec;
use crate::interleaved::{conversion, interleaved_image};
use crate::ops::{affine_warp, blend, contrast_brightness, preview};

/// Every case, atomic first. The host's adapters are listed once here; no device opens.
pub fn run(c: &mut Criterion) {
    let backends = Backends::probe();

    conversion::bench::atomic(c);
    contrast_brightness::bench::atomic(c);
    blend::bench::atomic(c);
    affine_warp::bench::atomic(c);

    interleaved_image::bench::integration(c);
    conversion::bench::integration(c);
    contrast_brightness::bench::integration(c, &backends);
    blend::bench::integration(c, &backends);
    affine_warp::bench::integration(c, &backends);
    preview::bench::integration(c);
    codec::bench::integration(c);
}
