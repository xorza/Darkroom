use common::{Buffer2, USize2, par};
use rayon::iter::ParallelIterator;

use crate::color::color_format::{ColorFormat, SampleType};
use crate::error::{ByteLenError, PlanesError};
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::test_internals::create_test_image;

/// One `MONO_U16` pixel is 2 bytes: 3 are refused with both lengths, and 2 make the image.
#[test]
fn data_of_another_length_is_refused() {
    let desc = InterleavedDesc::new(USize2::new(1, 1), ColorFormat::MONO_U16);
    let error = InterleavedImage::new_with_data(desc, vec![0; 3]).unwrap_err();
    assert_eq!(error, ByteLenError { desc, byte_len: 3 });
    assert_eq!(
        error.to_string(),
        "3 bytes are no 1x1 Mono u16 image, which holds 2"
    );
    let image = InterleavedImage::new_with_data(desc, vec![1, 0]).unwrap();
    assert_eq!(image.bytes(), &[1, 0]);
}

/// A `u8` format keeps the caller's allocation both ways; `u16` and `f32` copy into storage
/// aligned for their type, which a `Vec<u8>` does not promise.
#[test]
fn byte_vectors_are_reused_where_the_layout_allows() {
    for format in ColorFormat::ALL {
        let desc = InterleavedDesc::new(USize2::new(6, 2), format);
        let bytes: Vec<u8> = (0..desc.byte_len()).map(|i| (i * 7 % 251) as u8).collect();
        let given = bytes.clone();
        let pointer = given.as_ptr();
        let image = InterleavedImage::new_with_data(desc, given).unwrap();
        assert_eq!(image.bytes(), bytes, "{format}");
        assert_eq!(
            image.bytes().as_ptr() as usize % format.sample_type.byte_len(),
            0,
            "{format}: storage is aligned for its sample type"
        );
        assert_eq!(
            image.bytes().as_ptr() == pointer,
            format.sample_type.byte_len() == 1,
            "{format}"
        );

        let pointer = image.bytes().as_ptr();
        let back = image.into_bytes();
        assert_eq!(back, bytes, "{format}");
        assert_eq!(
            back.as_ptr() == pointer,
            format.sample_type.byte_len() == 1,
            "{format}"
        );
    }
}

/// Samples whose capacity is no whole number of pixels, 4 for one of 3, are copied once.
#[test]
fn samples_of_a_part_pixel_capacity_are_taken() {
    let mut samples = Vec::with_capacity(4);
    samples.extend([1_u8, 2, 3]);
    assert_eq!(samples.capacity(), 4);
    let desc = InterleavedDesc::new(USize2::new(1, 1), ColorFormat::RGB_U8);
    let image = InterleavedImage::from_samples(desc, samples);
    assert_eq!(image.bytes(), &[1, 2, 3]);
}

/// A copy over the pool holds the same bytes, in an allocation of its own: one pixel, and
/// a mono `u8` image of one copied piece, 256 KiB, and a byte. The bytes run through every
/// pattern, a float's NaNs among them.
#[test]
fn a_copy_over_the_pool_is_bit_exact() {
    for format in ColorFormat::ALL {
        for size in [USize2::new(1, 1), USize2::new(256 * 1024 + 1, 1)] {
            let desc = InterleavedDesc::new(size, format);
            let bytes: Vec<u8> = (0..desc.byte_len())
                .map(|idx| if idx % 11 < 4 { 255 } else { (idx % 251) as u8 })
                .collect();
            let image = InterleavedImage::new_with_data(desc, bytes).unwrap();
            let copy = image.par_clone();
            assert_eq!(copy.desc(), desc);
            assert_eq!(copy.bytes(), image.bytes(), "{desc}");
            assert_ne!(copy.bytes().as_ptr(), image.bytes().as_ptr());
        }
    }
}

#[test]
fn convert_to_the_same_format_keeps_the_allocation() {
    let image = create_test_image(ColorFormat::RGBA_U16, USize2::new(3, 2), 0);
    let pointer = image.bytes().as_ptr();
    assert_eq!(
        image.convert(ColorFormat::RGBA_U16).bytes().as_ptr(),
        pointer
    );
}

/// RGB 2×1: planes R = [1, 4], G = [2, 5], B = [3, 6] ⟷ interleaved [1, 2, 3, 4, 5, 6].
#[test]
fn planes_interleave_into_the_format_they_spell() {
    let planes = [
        Buffer2::new((2, 1), vec![1u8, 4]),
        Buffer2::new((2, 1), vec![2u8, 5]),
        Buffer2::new((2, 1), vec![3u8, 6]),
    ];
    let image = InterleavedImage::from(planes.each_ref());
    assert_eq!(
        image.desc(),
        InterleavedDesc::new(USize2::new(2, 1), ColorFormat::RGB_U8)
    );
    assert_eq!(image.bytes(), &[1, 2, 3, 4, 5, 6]);

    let back: [Buffer2<u8>; 3] = (&image).try_into().unwrap();
    assert_eq!(back, planes);
    let taken: [Buffer2<u8>; 3] = image.try_into().unwrap();
    assert_eq!(taken, planes);

    let mono = InterleavedImage::from([&Buffer2::new((3, 1), vec![10u16, 20, 30])]);
    assert_eq!(mono.desc().color_format(), ColorFormat::MONO_U16);
    assert_eq!(mono.bytes(), bytemuck::cast_slice::<u16, u8>(&[10, 20, 30]));
    // A mono image taken is its one plane, in the same allocation.
    let pointer = mono.bytes().as_ptr();
    let [plane]: [Buffer2<u16>; 1] = mono.try_into().unwrap();
    assert_eq!(plane.pixels(), &[10, 20, 30]);
    assert_eq!(plane.pixels().as_ptr().cast::<u8>(), pointer);
}

/// Interleaving planes is parallel work, so a loop body that converts them panics, as
/// `common::par` refuses nested work; at top level the conversion returns the image.
#[test]
#[should_panic(expected = "a parallel loop's body starts no parallel work")]
fn planes_converted_in_a_parallel_body_panic() {
    let plane = Buffer2::new((2, 1), vec![1.0f32, 2.0]);
    let convert = || {
        let image = InterleavedImage::from([&plane, &plane, &plane]);
        assert_eq!(
            image.desc(),
            InterleavedDesc::new(USize2::new(2, 1), ColorFormat::RGB_F32)
        );
    };
    convert();
    par::into_iter(0..2).for_each(|_| convert());
}

#[test]
fn deinterleaving_into_another_format_is_refused() {
    let image =
        InterleavedImage::new_zeroed(InterleavedDesc::new(USize2::new(2, 2), ColorFormat::RGB_U8));
    let refused = PlanesError::Mismatch {
        color_format: ColorFormat::RGB_U8,
        plane_count: 1,
        sample_type: SampleType::F32,
    };
    let result: Result<[Buffer2<f32>; 1], PlanesError> = (&image).try_into();
    assert_eq!(result.unwrap_err(), refused);
    let result: Result<[Buffer2<f32>; 1], PlanesError> = image.try_into();
    assert_eq!(result.unwrap_err(), refused);
    assert_eq!(
        refused.to_string(),
        "cannot deinterleave a RGB u8 image into 1 f32 planes"
    );
}

#[test]
#[should_panic(expected = "an image needs at least one pixel")]
fn empty_planes_are_refused() {
    let empty: Buffer2<f32> = Buffer2::new((0, 3), Vec::new());
    drop(InterleavedImage::from([&empty]));
}

/// A 3 × 2 image in each sample type, its samples numbered from 1 in storage order: the pixel at
/// each corner reads its own samples, in its own type, and one past each edge reads `None`.
#[test]
fn a_pixel_reads_at_each_corner_and_none_past_each_edge() {
    use glam::USizeVec2;

    use crate::color::pixel_sample::{Channels, PixelSample};

    let size = USize2::new(3, 2);
    // The corners in raster order; a pixel's first sample is number (x + 3·y)·channels + 1.
    let corners = [(0, 0), (2, 0), (0, 1), (2, 1)];
    let first = |(x, y): (usize, usize), channels: usize| (x + 3 * y) * channels + 1;
    let u8_image = InterleavedImage::from_samples(
        InterleavedDesc::new(size, ColorFormat::MONO_U8),
        (1..=6).collect::<Vec<u8>>(),
    );
    let u16_image = InterleavedImage::from_samples(
        InterleavedDesc::new(size, ColorFormat::RGB_U16),
        (1..=18).map(|v| v * 1000).collect::<Vec<u16>>(),
    );
    let f32_image = InterleavedImage::from_samples(
        InterleavedDesc::new(size, ColorFormat::RGBA_F32),
        (1..=24).map(|v| v as f32 / 8.0).collect::<Vec<f32>>(),
    );
    for corner in corners {
        let pos = USizeVec2::new(corner.0, corner.1);
        let k = first(corner, 1) as u8;
        assert_eq!(
            u8_image.sample(pos),
            Some(PixelSample::U8(Channels::Mono(k)))
        );
        let k = first(corner, 3) as u16;
        assert_eq!(
            u16_image.sample(pos),
            Some(PixelSample::U16(Channels::Rgb([
                k * 1000,
                (k + 1) * 1000,
                (k + 2) * 1000
            ])))
        );
        let k = first(corner, 4) as f32;
        assert_eq!(
            f32_image.sample(pos),
            Some(PixelSample::F32(Channels::Rgba([
                k / 8.0,
                (k + 1.0) / 8.0,
                (k + 2.0) / 8.0,
                (k + 3.0) / 8.0
            ])))
        );
    }
    for past in [
        USizeVec2::new(3, 0),
        USizeVec2::new(0, 2),
        USizeVec2::new(3, 2),
    ] {
        assert_eq!(u8_image.sample(past), None, "{past}");
        assert_eq!(u16_image.sample(past), None, "{past}");
        assert_eq!(f32_image.sample(past), None, "{past}");
    }
}
