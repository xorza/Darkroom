//! Image comparison utilities for testing.

use common::par;
use rayon::prelude::*;

use crate::color::color_format::SampleType;
use crate::color::sample::Sample;
use crate::interleaved::interleaved_image::InterleavedImage;

/// Largest channel difference in `f64`, normalized for integers and absolute for floats.
/// Subtracting in `f64` avoids rounding an `f32` difference before comparison.
///
/// # Panics
/// Unless the descriptors match.
pub(crate) fn max_pixel_diff(first: &InterleavedImage, second: &InterleavedImage) -> f64 {
    first.desc().assert_same(second.desc(), "img1/img2");

    let (a, b) = (first.bytes(), second.bytes());
    match first.desc().color_format().sample_type {
        SampleType::U8 => max_diff::<u8>(a, b),
        SampleType::U16 => max_diff::<u16>(a, b),
        SampleType::F32 => max_diff::<f32>(a, b),
    }
}

/// The largest `|a - b|` over two buffers read as `T` channel values, over `T`'s full scale.
fn max_diff<T>(a: &[u8], b: &[u8]) -> f64
where
    T: Sample + Into<f64>,
{
    let scale = f64::from(T::FULL_SCALE_F32);
    let a: &[T] = bytemuck::cast_slice(a);
    let b: &[T] = bytemuck::cast_slice(b);
    par::iter(a)
        .zip(b)
        .map(|(&a, &b)| (a.into() - b.into()).abs() / scale)
        .reduce(|| 0.0, f64::max)
}

/// Compare bytes, treating all NaNs as equal because operand order can change their unspecified
/// sign and payload.
///
/// # Panics
/// Unless the descriptors match.
pub(crate) fn pixels_equal(first: &InterleavedImage, second: &InterleavedImage) -> bool {
    first.desc().assert_same(second.desc(), "img1/img2");
    if !first.desc().color_format().sample_type.is_float() {
        return first.bytes() == second.bytes();
    }
    let a: &[f32] = bytemuck::cast_slice(first.bytes());
    let b: &[f32] = bytemuck::cast_slice(second.bytes());
    a.iter()
        .zip(b)
        .all(|(a, b)| a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()))
}

/// Asserts that a GPU result is the CPU reference to within what WGSL arithmetic allows.
///
/// The shaders evaluate the CPU's formulas in the same order, but WGSL lets a division err by
/// 2.5 ULP and lets a multiply-add fuse, so an `f32` result can differ by a few ULP — `1e-6` is
/// 8 ULP at one, the top of the range the ops produce. An integer result rounds such a value,
/// and one lying within those few ULP of a tie can land one step away.
#[cfg(feature = "wgpu")]
pub(crate) fn assert_matches_cpu(gpu: &InterleavedImage, cpu: &InterleavedImage, label: &str) {
    let tolerance = match cpu.desc().color_format().sample_type {
        SampleType::U8 => 1.0 / 255.0,
        SampleType::U16 => 1.0 / 65535.0,
        SampleType::F32 => 1e-6,
    };
    let difference = max_pixel_diff(gpu, cpu);
    assert!(
        difference <= tolerance,
        "{label}: GPU and CPU differ by {difference}, more than {tolerance}"
    );
}
