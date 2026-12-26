//! Image comparison utilities for testing.

use common::par;
use rayon::prelude::*;

use crate::color::color_format::SampleType;
use crate::color::sample::Sample;
use crate::interleaved::interleaved_image::InterleavedImage;

/// Largest channel difference in `f64`, normalized for integers and absolute for floats;
/// subtracting in `f64` avoids rounding an `f32` difference first. Equal samples and two NaNs
/// differ by nothing, a NaN beside a number by infinity.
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

fn max_diff<T>(a: &[u8], b: &[u8]) -> f64
where
    T: Sample + Into<f64>,
{
    let scale = f64::from(T::FULL_SCALE_F32);
    let a: &[T] = bytemuck::cast_slice(a);
    let b: &[T] = bytemuck::cast_slice(b);
    par::iter(a)
        .zip(b)
        .map(|(&a, &b)| {
            let (a, b): (f64, f64) = (a.into(), b.into());
            let difference = (a - b).abs() / scale;
            if a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()) {
                0.0
            } else if difference.is_nan() {
                f64::INFINITY
            } else {
                difference
            }
        })
        .reduce(|| 0.0, f64::max)
}

/// Compares bytes, treating all NaNs as equal because operand order can change their
/// unspecified sign and payload.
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
/// WGSL lets a division err by 2.5 ULP and a multiply-add fuse, so an `f32` result can
/// differ by a few ULP; `1e-6` is 8 ULP at one, the top of the range the ops produce. An
/// integer result rounds such a value, and one within those few ULP of a tie can land one
/// step away.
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

mod tests {
    use common::USize2;

    use crate::color::color_format::ColorFormat;
    use crate::interleaved::interleaved_desc::InterleavedDesc;
    use crate::interleaved::interleaved_image::InterleavedImage;
    use crate::test_internals::image_diff::max_pixel_diff;

    #[test]
    fn a_nan_beside_a_number_is_a_difference() {
        let pixel = |value: f32| {
            InterleavedImage::new_with_data(
                InterleavedDesc::new(USize2::new(1, 1), ColorFormat::MONO_F32),
                value.to_ne_bytes().to_vec(),
            )
            .unwrap()
        };
        for (first, second, difference) in [
            (f32::NAN, 0.5, f64::INFINITY),
            (0.5, f32::NAN, f64::INFINITY),
            (f32::NAN, f32::NAN, 0.0),
            (f32::INFINITY, f32::INFINITY, 0.0),
            (0.75, 0.5, 0.25),
        ] {
            assert_eq!(
                max_pixel_diff(&pixel(first), &pixel(second)),
                difference,
                "{first} {second}"
            );
        }
    }
}
