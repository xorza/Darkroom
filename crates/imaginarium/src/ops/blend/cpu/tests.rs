use common::{IntrospectEnum, USize2};
use simd::{IsaTier, U8_LANES};

use crate::color::color_format::{ColorFormat, SampleType};
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::ops::blend::cpu;
use crate::ops::blend::{Blend, BlendMode};
use crate::ops::clamp::Clamp;
use crate::ops::clamp::internals::hold;
use crate::test_internals::create_test_image;
use crate::test_internals::image_diff::{max_pixel_diff, pixels_equal};

/// `src` blended over a copy of `dst` through the public CPU entry point.
fn blend(params: Blend, src: &InterleavedImage, dst: &InterleavedImage) -> InterleavedImage {
    let mut output = dst.clone();
    params.apply_cpu(src, &mut output);
    output
}

/// Hand-computed from the formulas on `BlendMode`, through an `f32` image whose store keeps what
/// the clamp leaves:
///
/// - At alpha 1 the mix is the blended value alone: Add 0.6 + 0.2 = 0.8, and 0.7 + 0.6 = 1.3,
///   kept under `Black` and held at one under `BlackAndWhite`; Subtract 0.2 − 0.6 = −0.4, kept
///   under `None` and held at zero under `Black`, and 0.6 − 0.2 = 0.4; Multiply 0.12, by white the
///   destination, by black zero; Screen 1 − 0.4 · 0.8 = 0.68; Overlay below 0.5 doubles the
///   product, 2 · 0.6 · 0.2 = 0.24, and above it the screen, 1 − 2 · 0.4 · 0.2 = 0.84. Normal
///   passes −0.2 and 1.5 through under `None`, holds −0.2 at zero under `Black` and 1.5 at one
///   under `BlackAndWhite`.
/// - The alpha mix rides on top, `blended · alpha + dst · (1 − alpha)`, and the hold after it:
///   Multiply at 0.5 is 0.12 · 0.5 + 0.2 · 0.5 = 0.16, alpha 0 is the destination, and Subtract
///   at 0.5 is −0.4 · 0.5 + 0.2 · 0.5 = −0.1, held at zero under `Black`.
///
/// The operands and the expected values are decimals, which f32 holds to within 6e-8 each; two
/// products and a sum of them stay well inside 1e-6.
#[test]
fn blend_mode_formulas() {
    let rows = [
        (BlendMode::Normal, Clamp::Black, 1.0, 0.6, 0.2, 0.6),
        (BlendMode::Normal, Clamp::None, 1.0, -0.2, 0.5, -0.2),
        (BlendMode::Normal, Clamp::Black, 1.0, -0.2, 0.5, 0.0),
        (BlendMode::Normal, Clamp::Black, 1.0, 1.5, 0.5, 1.5),
        (BlendMode::Normal, Clamp::BlackAndWhite, 1.0, 1.5, 0.5, 1.0),
        (BlendMode::Add, Clamp::Black, 1.0, 0.6, 0.2, 0.8),
        (BlendMode::Add, Clamp::Black, 1.0, 0.7, 0.6, 1.3),
        (BlendMode::Add, Clamp::BlackAndWhite, 1.0, 0.7, 0.6, 1.0),
        (BlendMode::Subtract, Clamp::None, 1.0, 0.6, 0.2, -0.4),
        (BlendMode::Subtract, Clamp::Black, 1.0, 0.6, 0.2, 0.0),
        (BlendMode::Subtract, Clamp::Black, 1.0, 0.2, 0.6, 0.4),
        (BlendMode::Subtract, Clamp::Black, 0.5, 0.6, 0.2, 0.0),
        (BlendMode::Subtract, Clamp::None, 0.5, 0.6, 0.2, -0.1),
        (BlendMode::Multiply, Clamp::Black, 1.0, 0.6, 0.2, 0.12),
        (BlendMode::Multiply, Clamp::Black, 1.0, 1.0, 0.4, 0.4),
        (BlendMode::Multiply, Clamp::Black, 1.0, 0.0, 0.4, 0.0),
        (BlendMode::Screen, Clamp::Black, 1.0, 0.6, 0.2, 0.68),
        (BlendMode::Overlay, Clamp::Black, 1.0, 0.6, 0.2, 0.24),
        (BlendMode::Overlay, Clamp::Black, 1.0, 0.6, 0.8, 0.84),
        (BlendMode::Multiply, Clamp::Black, 0.5, 0.6, 0.2, 0.16),
        (BlendMode::Multiply, Clamp::Black, 0.0, 0.6, 0.2, 0.2),
    ];
    let pixel = |value: f32| {
        InterleavedImage::new_with_data(
            InterleavedDesc::new(USize2::new(1, 1), ColorFormat::MONO_F32),
            value.to_ne_bytes().to_vec(),
        )
        .unwrap()
    };
    for (mode, clamp, alpha, src, dst, want) in rows {
        let formula = hold(mode.blend(src, dst, alpha), clamp.low(), clamp.high(1.0));
        let output = blend(
            Blend::new(mode, alpha).clamp(clamp),
            &pixel(src),
            &pixel(dst),
        );
        let image = f32::from_ne_bytes(output.bytes().try_into().unwrap());
        for got in [formula, image] {
            assert!(
                (got - want).abs() < 1e-6,
                "{mode:?} {clamp:?}(src={src}, dst={dst}, alpha={alpha}) = {got}, want {want}"
            );
        }
    }
}

/// Every `u8` and `u16` value blended over itself by `Normal` at alpha 0.3 is itself: the mix
/// `v · 0.3 + v · 0.7` lands within a few f32 ulps of `v`, and rounding brings it back.
#[test]
fn blending_a_value_over_itself_keeps_it() {
    let bytes: Vec<u8> = (0..=u8::MAX).collect();
    let words: Vec<u16> = (0..=u16::MAX).collect();
    for (format, width, data) in [
        (ColorFormat::RGBA_U8, 64, bytes.clone()),
        (ColorFormat::MONO_U8, 256, bytes),
        (
            ColorFormat::RGBA_U16,
            16384,
            bytemuck::cast_slice(&words).to_vec(),
        ),
    ] {
        let image = InterleavedImage::new_with_data(
            InterleavedDesc::new(USize2::new(width, 1), format),
            data,
        )
        .unwrap();
        let output = blend(Blend::new(BlendMode::Normal, 0.3), &image, &image);
        assert!(
            pixels_equal(&image, &output),
            "{format}: off by {}",
            max_pixel_diff(&image, &output)
        );
    }
}

/// In every format, `Normal` at alpha 0 is the destination and at alpha 1 the source, exactly:
/// `blended · 0 + dst · 1` is `dst`, and the integer formats round-trip their `/ max` and `· max`
/// without loss.
#[test]
fn alpha_zero_returns_dst_and_alpha_one_returns_src() {
    for format in ColorFormat::ALL {
        let src = create_test_image(format, USize2::new(8, 4), 0);
        let dst = create_test_image(format, USize2::new(8, 4), 100);
        for (alpha, expected) in [(0.0, &dst), (1.0, &src)] {
            let output = blend(Blend::new(BlendMode::Normal, alpha), &src, &dst);
            assert!(
                pixels_equal(expected, &output),
                "alpha {alpha}, {format}: off by {}",
                max_pixel_diff(expected, &output)
            );
        }
    }
}

/// Every row length up to three steps of the widest kernel, 32 `u8` samples, and one more. Added
/// once, 0.25 over 0.5 is 0.75; a tail sample that two steps took would be 1.
#[test]
fn every_sample_of_a_row_is_blended_once() {
    let params = Blend::new(BlendMode::Add, 1.0);
    let row = |format, width, sample: &[u8]| {
        InterleavedImage::new_with_data(
            InterleavedDesc::new(USize2::new(width, 1), format),
            sample.repeat(width),
        )
        .unwrap()
    };
    // 64 + 127 = 191 and 16 384 + 32 767 = 49 151.
    let samples = [
        (ColorFormat::MONO_U8, vec![64], vec![127], vec![191]),
        (
            ColorFormat::MONO_U16,
            16_384_u16.to_ne_bytes().to_vec(),
            32_767_u16.to_ne_bytes().to_vec(),
            49_151_u16.to_ne_bytes().to_vec(),
        ),
        (
            ColorFormat::MONO_F32,
            0.25_f32.to_ne_bytes().to_vec(),
            0.5_f32.to_ne_bytes().to_vec(),
            0.75_f32.to_ne_bytes().to_vec(),
        ),
    ];
    for tier in IsaTier::supported() {
        for (format, src, dst, sum) in &samples {
            for width in 1..=3 * U8_LANES + 1 {
                let mut output = row(*format, width, dst);
                cpu::apply_on(tier, params, &row(*format, width, src), &mut output);
                assert_eq!(
                    output.bytes(),
                    row(*format, width, sum).bytes(),
                    "{tier} {format} {width}"
                );
            }
        }
    }
}

/// A step covers eight `u8` or two `f32` pixels. Widths 1, 3, 17 and 64 exercise short rows, tails
/// and whole steps. Include exceptional floats and a NaN alpha even for integer paths.
#[test]
fn every_tier_matches_the_scalar_reference() {
    for tier in IsaTier::supported() {
        for format in ColorFormat::ALL {
            for width in [1, 3, 17, 64] {
                let src = create_test_image(format, USize2::new(width, 3), 0);
                let mut dst = create_test_image(format, USize2::new(width, 3), 100);
                if format.sample_type == SampleType::F32 {
                    let specials = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5, 1.5, -0.0];
                    let samples: &mut [f32] = bytemuck::cast_slice_mut(dst.bytes_mut());
                    for (sample, special) in
                        samples.iter_mut().step_by(5).zip(specials.iter().cycle())
                    {
                        *sample = *special;
                    }
                }

                for (mode, clamp) in BlendMode::ALL
                    .iter()
                    .flat_map(|&mode| Clamp::ALL.iter().map(move |&clamp| (mode, clamp)))
                {
                    for alpha in [0.0, 0.35, 1.0, f32::NAN] {
                        let params = Blend::new(mode, alpha).clamp(clamp);
                        let mut output = dst.clone();
                        cpu::apply_on(tier, params, &src, &mut output);
                        let reference = scalar(params, &src, &dst);

                        assert!(
                            pixels_equal(&reference, &output),
                            "{tier} {format} {mode:?} {clamp:?} alpha={alpha} width={width}: \
                             kernel and scalar reference differ by {}",
                            max_pixel_diff(&reference, &output)
                        );
                    }
                }
            }
        }
    }
}

/// The hold is a pair of compare-selects, so it keeps what is not past an end: a NaN under every
/// clamp, and a `−0`, which is not below black. `−0 − +0` blended at alpha one is
/// `−0 · 1 + (−0) · 0 = −0`, and `Black` leaves it `−0`; −0.25 it holds at `+0`.
#[test]
fn the_hold_keeps_nan_and_negative_zero() {
    for &clamp in Clamp::ALL {
        assert!(
            hold(f32::NAN, clamp.low(), clamp.high(1.0)).is_nan(),
            "{clamp:?}"
        );
    }
    let zero = BlendMode::Subtract.blend(0.0, -0.0, 1.0);
    assert_eq!(zero.to_bits(), (-0.0f32).to_bits());
    let black = Clamp::Black;
    assert_eq!(
        hold(zero, black.low(), black.high(1.0)).to_bits(),
        (-0.0f32).to_bits()
    );
    assert_eq!(
        hold(-0.25, black.low(), black.high(1.0)).to_bits(),
        0.0f32.to_bits()
    );
}

/// The scalar reference over every row of `src` and `dst`, past the kernels.
fn scalar(params: Blend, src: &InterleavedImage, dst: &InterleavedImage) -> InterleavedImage {
    let mut output = dst.clone();
    let format = src.desc().color_format();
    let stride = src.desc().row_byte_len();
    let rows = src.bytes().chunks(stride);
    for (src_row, dst_row) in rows.zip(output.bytes_mut().chunks_mut(stride)) {
        cpu::internals::scalar_row(params, format, src_row, dst_row);
    }
    output
}
