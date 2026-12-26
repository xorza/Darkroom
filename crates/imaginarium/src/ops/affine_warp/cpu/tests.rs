use super::*;
use crate::color::color_format::ColorFormat;
use crate::test_internals::create_test_image;
use crate::test_internals::image_diff::pixels_equal;
use common::USize2;
use glam::Vec2;
use std::f32::consts::FRAC_PI_2;

fn image_u8(size: USize2, fmt: ColorFormat, bytes: Vec<u8>) -> InterleavedImage {
    InterleavedImage::new_with_data(InterleavedDesc::new(size, fmt), bytes).unwrap()
}

fn image_f32(size: USize2, fmt: ColorFormat, values: &[f32]) -> InterleavedImage {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    InterleavedImage::new_with_data(InterleavedDesc::new(size, fmt), bytes).unwrap()
}

/// Identity is a bit-exact copy for every format and both filters.
#[test]
fn test_identity_is_exact_all_formats() {
    for &filter in &[FilterMode::Nearest, FilterMode::Bilinear] {
        for format in ColorFormat::ALL {
            let input = create_test_image(format, USize2::new(13, 7), 0);
            let mut output = InterleavedImage::new_zeroed(input.desc());

            AffineWarp::new()
                .filter(filter)
                .apply_cpu(&input, &mut output);

            assert!(
                pixels_equal(&input, &output),
                "identity changed pixels for {format} with {filter:?}"
            );
        }
    }
}

/// Integer translation shifts pixels exactly and zero-fills the exposed edge.
/// Input row [10,20,30,40] translated +1 in x becomes [0,10,20,30].
#[test]
fn test_integer_translate_shifts_pixels() {
    let input = image_u8(
        USize2::new(4, 1),
        ColorFormat::MONO_U8,
        vec![10, 20, 30, 40],
    );
    let mut output = InterleavedImage::new_zeroed(input.desc());

    AffineWarp::new()
        .translate(Vec2::new(1.0, 0.0))
        .filter(FilterMode::Bilinear)
        .apply_cpu(&input, &mut output);

    assert_eq!(output.bytes(), &[0, 10, 20, 30]);
}

/// Each step acts on what those before it made: (50, 50) stays under a quarter turn about itself,
/// then shifts to (60, 50); twice as far from (50, 50) and then shifted, (60, 50) is at (80, 50).
/// In the other order the shift itself is turned to (50, 60), or doubled to (90, 50).
#[test]
fn steps_apply_in_the_order_of_the_calls() {
    let center = Vec2::splat(50.0);
    let shift = Vec2::new(10.0, 0.0);
    let turned = |warp: AffineWarp| warp.rotate_around(FRAC_PI_2, center);
    let doubled = |warp: AffineWarp| warp.scale_around(Vec2::splat(2.0), center);
    for (warp, from, to) in [
        (
            turned(AffineWarp::new()).translate(shift),
            center,
            [60.0, 50.0],
        ),
        (
            turned(AffineWarp::new().translate(shift)),
            center,
            [50.0, 60.0],
        ),
        (
            doubled(AffineWarp::new()).translate(shift),
            center + shift,
            [80.0, 50.0],
        ),
        (
            doubled(AffineWarp::new().translate(shift)),
            center + shift,
            [90.0, 50.0],
        ),
        (
            AffineWarp::new().scale(Vec2::splat(0.5)).translate(shift),
            center,
            [35.0, 25.0],
        ),
        (
            AffineWarp::new().rotate(FRAC_PI_2).translate(shift),
            center,
            [-40.0, 50.0],
        ),
    ] {
        let point = warp.transform.transform_point2(from);
        // The cosine of π/2 as an `f32` is −4.4e-8, off by 50 times that on these points.
        assert!(
            point.abs_diff_eq(Vec2::from_array(to), 1e-4),
            "{point} {to:?}"
        );
    }
}

/// A half-pixel shift samples each pixel's left edge, which is the pixel's own, so none is doubled
/// or dropped: the centre 0.5, 1.5, … shifts to 0, 1, ….
#[test]
fn nearest_keeps_every_pixel_of_a_half_pixel_shift() {
    let input = image_u8(
        USize2::new(4, 1),
        ColorFormat::MONO_U8,
        vec![10, 20, 30, 40],
    );
    for (shift, shifted) in [(0.5, [10, 20, 30, 40]), (0.75, [0, 10, 20, 30])] {
        let mut output = InterleavedImage::new_zeroed(input.desc());
        AffineWarp::new()
            .translate(Vec2::new(shift, 0.0))
            .filter(FilterMode::Nearest)
            .apply_cpu(&input, &mut output);
        assert_eq!(output.bytes(), &shifted, "{shift}");
    }
}

/// A nearest 2× downscale of a row samples between two pixels, at 1 and 3, and takes the later: pixels 1
/// and 3 of [10, 20, 30, 40].
#[test]
fn nearest_takes_the_later_pixel_on_a_tie() {
    let input = image_u8(
        USize2::new(4, 1),
        ColorFormat::MONO_U8,
        vec![10, 20, 30, 40],
    );
    let mut output = InterleavedImage::new_zeroed(InterleavedDesc::new(
        USize2::new(2, 1),
        ColorFormat::MONO_U8,
    ));

    AffineWarp::new()
        .scale(Vec2::new(0.5, 1.0))
        .filter(FilterMode::Nearest)
        .apply_cpu(&input, &mut output);

    assert_eq!(output.bytes(), &[20, 40]);
}

/// Bilinear with a half-pixel translation averages adjacent samples 50/50.
/// `src_x` = ox - 0.5 → floor ox-1, fx 0.5. Powers-of-two weights keep the f32
/// math exact: [0.25,0.75,0.5] → [0.125, 0.5, 0.625].
#[test]
fn test_bilinear_half_pixel_average() {
    let input = image_f32(USize2::new(3, 1), ColorFormat::MONO_F32, &[0.25, 0.75, 0.5]);
    let mut output = InterleavedImage::new_zeroed(InterleavedDesc::new(
        USize2::new(3, 1),
        ColorFormat::MONO_F32,
    ));

    AffineWarp::new()
        .translate(Vec2::new(0.5, 0.0))
        .filter(FilterMode::Bilinear)
        .apply_cpu(&input, &mut output);

    let out: &[f32] = bytemuck::cast_slice(output.bytes());
    assert_eq!(out, &[0.125, 0.5, 0.625]);
}

/// RGBA alpha is interpolated, not forced opaque, and the color weighed by it: at the midpoint of
/// clear black and opaque white the alpha is exactly 0.5 and the color white.
#[test]
fn test_rgba_alpha_is_interpolated() {
    let input = image_f32(
        USize2::new(2, 1),
        ColorFormat::RGBA_F32,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    let mut output = InterleavedImage::new_zeroed(InterleavedDesc::new(
        USize2::new(2, 1),
        ColorFormat::RGBA_F32,
    ));

    AffineWarp::new()
        .translate(Vec2::new(0.5, 0.0))
        .filter(FilterMode::Bilinear)
        .apply_cpu(&input, &mut output);

    let out: &[f32] = bytemuck::cast_slice(output.bytes());
    // Pixel 0 mixes the clear pixel with the outside; pixel 1 is the 0/1 midpoint.
    assert_eq!(out, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.5]);
}

/// Red beside a clear pixel, shifted by half a pixel: each output pixel is half red and half clear,
/// all of it red at an alpha of 127.5, to the even 128. No black of the clear one shows.
#[test]
fn a_clear_pixel_lends_no_color() {
    let input = image_u8(
        USize2::new(2, 1),
        ColorFormat::RGBA_U8,
        vec![255, 0, 0, 255, 0, 0, 0, 0],
    );
    let mut output = InterleavedImage::new_zeroed(input.desc());
    AffineWarp::new()
        .translate(Vec2::new(0.5, 0.0))
        .apply_cpu(&input, &mut output);
    assert_eq!(output.bytes(), &[255, 0, 0, 128, 255, 0, 0, 128]);
}

/// An opaque RGBA image turns to the bits of the RGB one wherever no tap lies outside the image: at
/// alphas that are equal the color takes the fractions as they are. A turn by 0.3 about the center
/// keeps the 21 × 9 middle of 61 × 41 inside: its corners lie √(10.5² + 4.5²) = 11.4 from the
/// center, and the nearest edge 20.5.
#[test]
fn an_opaque_image_mixes_as_one_without_alpha() {
    let size = USize2::new(61, 41);
    let warp = AffineWarp::new().rotate_around(0.3, Vec2::new(30.5, 20.5));
    for (with_alpha, without) in [
        (ColorFormat::RGBA_U8, ColorFormat::RGB_U8),
        (ColorFormat::RGBA_U16, ColorFormat::RGB_U16),
        (ColorFormat::RGBA_F32, ColorFormat::RGB_F32),
    ] {
        let rgb = create_test_image(without, size, 3);
        let warped = |input: &InterleavedImage| {
            let mut output = InterleavedImage::new_zeroed(input.desc());
            warp.apply_cpu(input, &mut output);
            output
        };
        let expected = warped(&rgb).convert_to(with_alpha);
        let output = warped(&rgb.convert_to(with_alpha));
        let pixel = with_alpha.byte_len();
        for y in 16..25 {
            let row = y * size.width * pixel;
            let middle = row + 20 * pixel..row + 41 * pixel;
            assert_eq!(
                output.bytes()[middle.clone()],
                expected.bytes()[middle],
                "{with_alpha} row {y}"
            );
        }
    }
}

/// A transform that maps every output pixel outside the input yields zeros, alpha included.
#[test]
fn test_fully_out_of_bounds_is_zero_all_formats() {
    for format in ColorFormat::ALL {
        let input = create_test_image(format, USize2::new(3, 3), 0);
        let mut output = InterleavedImage::new_zeroed(input.desc());

        AffineWarp::new()
            .translate(Vec2::new(1000.0, 1000.0))
            .apply_cpu(&input, &mut output);

        assert!(
            output.bytes().iter().all(|&b| b == 0),
            "off-screen transform left non-zero pixels for {format}"
        );
    }
}

/// Nearest doubles each pixel of a row. Bilinear samples it at 0.25, 0.75, 1.25 and 1.75, and at
/// 0.25 of a height of one: ¾ of the row and ¼ of the outside. Between the centers at 0.5 and 1.5
/// it gives 0, ¼ · 100 and ¾ · 100, and past the last ¾ · 100 + ¼ · 0, all times ¾: 0, 18.75,
/// 56.25, 56.25.
#[test]
fn test_filter_modes_differ_on_upscale() {
    let input = image_u8(USize2::new(2, 1), ColorFormat::MONO_U8, vec![0, 100]);
    let out_desc = InterleavedDesc::new(USize2::new(4, 1), ColorFormat::MONO_U8);

    let mut nearest = InterleavedImage::new_zeroed(out_desc);
    AffineWarp::new()
        .scale(Vec2::new(2.0, 2.0))
        .filter(FilterMode::Nearest)
        .apply_cpu(&input, &mut nearest);

    let mut bilinear = InterleavedImage::new_zeroed(out_desc);
    AffineWarp::new()
        .scale(Vec2::new(2.0, 2.0))
        .filter(FilterMode::Bilinear)
        .apply_cpu(&input, &mut bilinear);

    assert_eq!(nearest.bytes(), &[0, 0, 100, 100]);
    assert_eq!(bilinear.bytes(), &[0, 19, 56, 56]);
}

/// Rotation exercises edge taps, including reads beyond the final pixel. Scaling changes the output
/// size. The widths cover partial groups and rows shorter than one group. Mono uses the scalar
/// reference.
#[test]
fn every_tier_matches_the_scalar_reference() {
    let rotation = AffineWarp::new().rotate_around(0.7, Vec2::new(18.5, 9.5));
    let upscale = AffineWarp::new().scale(Vec2::splat(2.0));
    let downscale = AffineWarp::new().scale(Vec2::new(0.5, 0.75));
    for tier in IsaTier::supported() {
        for format in ColorFormat::ALL {
            for width in [3, 13, 37, 70] {
                let input = create_test_image(format, USize2::new(width, 19), 7);
                for (warp, output) in [
                    (rotation, USize2::new(width, 19)),
                    (upscale, USize2::new(2 * width, 38)),
                    (downscale, USize2::new(width.div_ceil(2), 15)),
                ] {
                    let warp = warp.filter(FilterMode::Bilinear);
                    let desc = InterleavedDesc::new(output, format);
                    let mut scalar = InterleavedImage::new_zeroed(desc);
                    let mut kernel = InterleavedImage::new_zeroed(desc);

                    apply_scalar(&warp, &input, &mut scalar);
                    apply_on(tier, &warp, &input, &mut kernel);

                    assert!(
                        pixels_equal(&scalar, &kernel),
                        "{tier} diverged from the scalar reference for {format}, width {width}, \
                         {warp:?}"
                    );
                }
            }
        }
    }
}

/// A float image's NaN, infinities and out-of-range samples interpolate as the reference
/// interpolates them, in every lane of the transposed loads, the alphas among them.
#[test]
fn special_floats_interpolate_as_the_reference() {
    let warp = AffineWarp::new()
        .rotate_around(0.3, Vec2::new(10.0, 4.0))
        .filter(FilterMode::Bilinear);
    for format in [ColorFormat::RGB_F32, ColorFormat::RGBA_F32] {
        let mut input = create_test_image(format, USize2::new(21, 9), 3);
        let specials = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            1.5,
            -0.0,
            0.0,
        ];
        // Seven values every five samples: each reaches each channel.
        let samples: &mut [f32] = bytemuck::cast_slice_mut(input.bytes_mut());
        for (sample, special) in samples.iter_mut().step_by(5).zip(specials.iter().cycle()) {
            *sample = *special;
        }
        let mut scalar = InterleavedImage::new_zeroed(input.desc());
        apply_scalar(&warp, &input, &mut scalar);
        for tier in IsaTier::supported() {
            let mut output = InterleavedImage::new_zeroed(input.desc());
            apply_on(tier, &warp, &input, &mut output);
            assert!(pixels_equal(&scalar, &output), "{tier} {format}");
        }
    }
}

/// A half-pixel shift averages neighbours, and an average on a tie rounds to even: 11 and 12
/// give 11.5 → 12, 10 and 11 give 10.5 → 10.
#[test]
fn bilinear_rounds_ties_to_even() {
    let input = image_u8(
        USize2::new(4, 1),
        ColorFormat::MONO_U8,
        vec![10, 11, 11, 12],
    );
    let mut output = InterleavedImage::new_zeroed(input.desc());
    AffineWarp::new()
        .translate(Vec2::new(0.5, 0.0))
        .filter(FilterMode::Bilinear)
        .apply_cpu(&input, &mut output);
    // Pixel 0 averages the zero outside the image with 10: 5. Then 10.5, 11, 11.5.
    assert_eq!(output.bytes(), &[5, 10, 11, 12]);
}

/// A zero or subnormal determinant, a non-finite coefficient, and a normal determinant whose
/// inverse overflows are each refused; a small but representable scale is not.
#[test]
fn invertibility_needs_a_normal_determinant_and_a_finite_inverse() {
    let scaled = |x: f32, y: f32| AffineWarp::new().scale(Vec2::new(x, y));
    assert!(scaled(1.0, 1.0).is_invertible());
    assert!(scaled(1e-3, 1e-3).is_invertible());
    assert!(!scaled(0.0, 1.0).is_invertible());
    // 1e-20 · 1e-20 = 1e-40 is below f32::MIN_POSITIVE ≈ 1.18e-38: subnormal.
    assert!(!scaled(1e-20, 1e-20).is_invertible());
    // The determinant 1e-39 · 1e10 = 1e-29 is normal, but the inverse's 1e10 / 1e-29 = 1e39 is
    // past f32::MAX ≈ 3.4e38.
    assert!(!scaled(1e-39, 1e10).is_invertible());
    assert!(!scaled(f32::NAN, 1.0).is_invertible());
    assert!(
        !AffineWarp::new()
            .translate(Vec2::new(f32::INFINITY, 0.0))
            .is_invertible()
    );
    assert!(!AffineWarp::new().rotate(f32::NAN).is_invertible());
}

#[test]
#[should_panic(expected = "the transform is not invertible")]
fn a_singular_transform_is_refused() {
    let input = image_u8(USize2::new(2, 1), ColorFormat::MONO_U8, vec![1, 2]);
    let mut output = InterleavedImage::new_zeroed(input.desc());
    AffineWarp::new()
        .scale(Vec2::new(0.0, 1.0))
        .apply_cpu(&input, &mut output);
}
