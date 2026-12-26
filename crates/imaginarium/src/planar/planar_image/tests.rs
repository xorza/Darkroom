use common::{Buffer2, USize2};

use crate::color::color_format::{ColorFormat, SampleType};
use crate::error::{DescError, PlanesError};
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::planar::channel_layout::ChannelLayout;
use crate::planar::planar_desc::PlanarDesc;
use crate::planar::planar_image::PlanarImage;
use crate::test_internals::create_test_image;

fn f32_image(format: ColorFormat, size: USize2, samples: &[f32]) -> InterleavedImage {
    InterleavedImage::new_with_data(
        InterleavedDesc::new(size, format),
        bytemuck::cast_slice(samples).to_vec(),
    )
    .unwrap()
}

/// Interleaved RGB samples split into row-major planes, and back into the same samples.
#[test]
fn interleaved_samples_split_into_planes_and_back() {
    let samples: Vec<f32> = (1..=12).map(|v| v as f32).collect();
    let image =
        PlanarImage::from_interleaved(PlanarDesc::new((2, 2), ChannelLayout::Rgb), samples.clone());
    assert_eq!(image.channel(0).pixels(), &[1.0, 4.0, 7.0, 10.0]);
    assert_eq!(image.channel(1).pixels(), &[2.0, 5.0, 8.0, 11.0]);
    assert_eq!(image.channel(2).pixels(), &[3.0, 6.0, 9.0, 12.0]);

    let interleaved = InterleavedImage::from(&image);
    assert_eq!(
        interleaved.desc(),
        InterleavedDesc::new(USize2::new(2, 2), ColorFormat::RGB_F32)
    );
    assert_eq!(
        interleaved.bytes(),
        bytemuck::cast_slice::<f32, u8>(&samples)
    );

    let mono = PlanarImage::from_interleaved(
        PlanarDesc::new((3, 2), ChannelLayout::Mono),
        vec![0.0, 0.25, 0.5, 0.75, 1.0, 0.5],
    );
    let interleaved = InterleavedImage::from(&mono);
    assert_eq!(interleaved.desc().color_format(), ColorFormat::MONO_F32);
    assert_eq!(
        interleaved.bytes(),
        bytemuck::cast_slice::<f32, u8>(&[0.0, 0.25, 0.5, 0.75, 1.0, 0.5])
    );
}

/// Each plane is the allocation it came in, from samples or from a buffer.
#[test]
fn planes_keep_their_allocations() {
    let plane = vec![1.0, 2.0, 3.0, 4.0];
    let pointer = plane.as_ptr();
    let image =
        PlanarImage::from_planar_channels(PlanarDesc::new((2, 2), ChannelLayout::Mono), [plane]);
    assert!(image.is_mono());
    assert_eq!(image.desc(), PlanarDesc::new((2, 2), ChannelLayout::Mono));
    assert_eq!(image.channel(0).pixels().as_ptr(), pointer);

    let planes = [
        Buffer2::new((2, 1), vec![7.0, 8.0]),
        Buffer2::new((2, 1), vec![9.0, 10.0]),
        Buffer2::new((2, 1), vec![11.0, 12.0]),
    ];
    let green = planes[1].pixels().as_ptr();
    let image = PlanarImage::new_rgb(planes);
    assert!(image.is_rgb());
    assert_eq!(image.desc(), PlanarDesc::new((2, 1), ChannelLayout::Rgb));
    assert_eq!(image.channel(1).pixels(), &[9.0, 10.0]);
    assert_eq!(image.channel(1).pixels().as_ptr(), green);
    assert_eq!(image.into_rgb()[1].pixels().as_ptr(), green);
}

#[test]
fn a_channel_written_is_its_plane() {
    let mut image = PlanarImage::new_zeroed(PlanarDesc::new((2, 2), ChannelLayout::Rgb));
    image.channel_mut(2)[3] = 40.0;
    image.rgb_planes_mut()[0][1] = 10.0;
    assert_eq!(image.channel(0).pixels(), &[0.0, 10.0, 0.0, 0.0]);
    assert_eq!(image.channel(1).pixels(), &[0.0; 4]);
    assert_eq!(image.channel(2).pixels(), &[0.0, 0.0, 0.0, 40.0]);
}

/// The samples of a plane past one copied piece, 65,536 `f32`s, with a NaN of its own bits.
fn long_plane(offset: f32) -> Buffer2<f32> {
    let mut samples: Vec<f32> = (0..=65_536)
        .map(|idx| idx as f32 / 65_536.0 - offset)
        .collect();
    samples[7] = f32::from_bits(0x7fc1_2345);
    Buffer2::new((65_537, 1), samples)
}

/// A copy over the pool holds the same bits, of one plane and of three.
#[test]
fn a_copy_over_the_pool_is_bit_exact() {
    let bits = |image: &PlanarImage| -> Vec<Vec<u32>> {
        let planes = image.planes().iter();
        planes
            .map(|plane| plane.pixels().iter().map(|v| v.to_bits()).collect())
            .collect()
    };
    for image in [
        PlanarImage::new_mono(Buffer2::new((1, 1), vec![0.25])),
        PlanarImage::new_mono(long_plane(0.0)),
        PlanarImage::new_rgb([0.0, 0.25, 0.5].map(long_plane)),
    ] {
        let copy = image.par_clone();
        assert_eq!(copy.desc(), image.desc());
        assert_eq!(bits(&copy), bits(&image));
    }
}

/// Planes convert to the bytes their interleaved image converts to, in every format, their own
/// included, at a row that leaves each vector width a part of a group.
#[test]
fn planes_convert_as_their_interleaved_image() {
    let size = USize2::new(37, 3);
    let plane = |offset: f32| {
        // From below 0 to past 1, so a narrower format saturates at both ends.
        Buffer2::from_fn(size, |pos| {
            (pos.y * size.width + pos.x) as f32 / 90.0 - offset
        })
    };
    for planes in [
        PlanarImage::new_mono(plane(0.1)),
        PlanarImage::new_rgb([plane(0.0), plane(0.1), plane(0.2)]),
    ] {
        for format in ColorFormat::ALL {
            let converted = planes.convert_to(format);
            let expected = InterleavedImage::from(&planes).convert_to(format);
            assert_eq!(converted.desc(), expected.desc());
            assert_eq!(converted.bytes(), expected.bytes(), "{format}");
        }
    }
}

/// Planes that are no image are refused with what is wrong: an RGB plane of 1×1 beside a first of
/// 2×1, and a plane 0 pixels wide.
#[test]
fn planes_that_are_no_image_are_refused() {
    let mismatched = PlanarImage::checked_rgb([
        Buffer2::new((2, 1), vec![1.0, 2.0]),
        Buffer2::new((1, 1), vec![3.0]),
        Buffer2::new((2, 1), vec![4.0, 5.0]),
    ]);
    assert_eq!(
        mismatched.unwrap_err(),
        DescError::PlaneSize {
            expected: USize2::new(2, 1),
            got: USize2::new(1, 1)
        }
    );
    let empty = PlanarImage::checked_mono(Buffer2::<f32>::new((0, 4), vec![]));
    assert_eq!(empty.unwrap_err(), DescError::ZeroWidth);
}

#[test]
#[should_panic(expected = "2x1x3 holds fewer planes")]
fn a_fourth_plane_is_refused() {
    let _image = PlanarImage::from_planar_channels(
        PlanarDesc::new((2, 1), ChannelLayout::Rgb),
        vec![vec![0.0; 2]; 4],
    );
}

/// `f32` represents every `u8` and `u16` sample value precisely enough for a byte-exact round trip.
/// Sources with alpha require explicit removal.
#[test]
fn each_format_round_trips_through_the_planes_or_is_refused() {
    for format in ColorFormat::ALL {
        let image = create_test_image(format, USize2::new(5, 3), 7);
        let f32_format = ColorFormat::new(format.without_alpha().channel_count, SampleType::F32);
        let converted = image.convert_to(f32_format);
        let dropped = PlanarImage::without_alpha(&image);
        assert_eq!(
            InterleavedImage::from(&dropped).bytes(),
            converted.bytes(),
            "{format}"
        );
        if format.has_alpha() {
            for result in [PlanarImage::try_from(&image), PlanarImage::try_from(image)] {
                assert_eq!(
                    result.unwrap_err(),
                    PlanesError::Alpha {
                        color_format: format
                    },
                    "{format}"
                );
            }
            continue;
        }
        let borrowed = PlanarImage::try_from(&image).unwrap();
        let taken = PlanarImage::try_from(image.clone()).unwrap();
        for planes in [borrowed, taken] {
            assert_eq!(
                planes.channel_count(),
                format.channel_count.count(),
                "{format}"
            );
            let back = InterleavedImage::from(&planes).convert(format);
            assert_eq!(back.desc(), image.desc(), "{format}");
            assert_eq!(back.bytes(), image.bytes(), "{format}");
        }
    }
}

/// A `MONO_F32` image taken hands its allocation to its plane, and the plane taken back hands it
/// to the image.
#[test]
fn a_mono_f32_image_taken_keeps_its_allocation() {
    let image = f32_image(ColorFormat::MONO_F32, USize2::new(3, 1), &[0.5, 1.0, 2.0]);
    let pointer = image.bytes().as_ptr();
    let planes = PlanarImage::try_from(image).unwrap();
    assert_eq!(planes.channel(0).pixels(), &[0.5, 1.0, 2.0]);
    assert_eq!(planes.channel(0).pixels().as_ptr().cast(), pointer);
    let image = InterleavedImage::from(planes);
    assert_eq!(image.desc().color_format(), ColorFormat::MONO_F32);
    assert_eq!(image.bytes().as_ptr(), pointer);
    assert_eq!(
        image.bytes(),
        bytemuck::cast_slice::<f32, u8>(&[0.5, 1.0, 2.0])
    );
}

/// Dropping alpha keeps each color channel exactly, in the sample type it had: RGBA becomes RGB,
/// and an image with no alpha is itself.
#[test]
fn without_alpha_keeps_the_color_channels() {
    let rgba = f32_image(
        ColorFormat::RGBA_F32,
        USize2::new(2, 1),
        &[1.0, 0.25, 0.0, 0.5, 0.0, 1.0, 0.75, 1.0],
    );
    let rgb = rgba.without_alpha();
    assert_eq!(rgb.desc().color_format(), ColorFormat::RGB_F32);
    assert_eq!(
        rgb.bytes(),
        bytemuck::cast_slice::<f32, u8>(&[1.0, 0.25, 0.0, 0.0, 1.0, 0.75])
    );

    for format in ColorFormat::ALL {
        let image = create_test_image(format, USize2::new(4, 2), 1);
        let dropped = image.clone().without_alpha();
        assert_eq!(
            dropped.desc().color_format(),
            format.without_alpha(),
            "{format}"
        );
        let sample = format.sample_type.byte_len();
        let kept = format.without_alpha().channel_count.count() * sample;
        let expected: Vec<u8> = image
            .bytes()
            .chunks_exact(format.byte_len())
            .flat_map(|pixel| &pixel[..kept])
            .copied()
            .collect();
        assert_eq!(dropped.bytes(), expected, "{format}");
    }
}

/// A 2 × 3 plane set reads each corner's samples, one a plane, in mono and RGB; one past each edge
/// reads `None`.
#[test]
fn a_pixel_reads_one_sample_a_plane_and_none_past_each_edge() {
    use glam::USizeVec2;

    use crate::color::pixel_sample::{Channels, PixelSample};

    // Interleaved RGB numbered from 1: the pixel at (x, y) starts at 3·(x + 2·y) + 1.
    let samples: Vec<f32> = (1..=18).map(|v| v as f32).collect();
    let rgb = PlanarImage::from_interleaved(PlanarDesc::new((2, 3), ChannelLayout::Rgb), samples);
    let mono = PlanarImage::new_mono(Buffer2::new((2, 3), (1..=6).map(|v| v as f32).collect()));
    for (x, y) in [(0, 0), (1, 0), (0, 2), (1, 2)] {
        let pos = USizeVec2::new(x, y);
        let k = (3 * (x + 2 * y) + 1) as f32;
        assert_eq!(
            rgb.sample(pos),
            Some(PixelSample::F32(Channels::Rgb([k, k + 1.0, k + 2.0])))
        );
        let k = (x + 2 * y + 1) as f32;
        assert_eq!(mono.sample(pos), Some(PixelSample::F32(Channels::Mono(k))));
    }
    for past in [USizeVec2::new(2, 0), USizeVec2::new(0, 3)] {
        assert_eq!(rgb.sample(past), None, "{past}");
        assert_eq!(mono.sample(past), None, "{past}");
    }
}
