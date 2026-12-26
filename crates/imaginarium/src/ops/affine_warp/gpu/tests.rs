use common::USize2;
use glam::Vec2;

use crate::color::color_format::ColorFormat;
use crate::gpu::gpu_image::GpuImage;
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::ops::affine_warp::{AffineWarp, FilterMode};
use crate::test_internals::create_test_image;
use crate::test_internals::gpu::test_gpu;
use crate::test_internals::image_diff::assert_matches_cpu;

/// A few ULP can change the nearest pixel, so test nearest only at exact positions: identity,
/// doubling and shifts, one of them past the image. Bilinear sampling is continuous and also covers
/// rotation and shrinking. The output holds another image before, of which nothing stays.
#[test]
fn gpu_matches_cpu() {
    let gpu = test_gpu();
    let (width, height) = (13, 9);
    let center = Vec2::new(6.5, 4.5);
    let cases = [
        (AffineWarp::new(), [width, height], true),
        (
            AffineWarp::new().scale(Vec2::splat(2.0)),
            [2 * width, 2 * height],
            true,
        ),
        (
            AffineWarp::new().rotate_around(0.3, center),
            [width, height],
            false,
        ),
        (AffineWarp::new().scale(Vec2::new(0.5, 0.75)), [7, 7], false),
        (
            AffineWarp::new().translate(Vec2::new(0.5, 0.0)),
            [width, height],
            true,
        ),
        (
            AffineWarp::new().translate(Vec2::splat(1000.0)),
            [width, height],
            true,
        ),
    ];
    for format in ColorFormat::ALL {
        let image = create_test_image(format, USize2::new(width, height), 3);
        let input = GpuImage::from_image(gpu, &image).unwrap();
        for (warp, [out_w, out_h], exact) in cases {
            let filters: &[FilterMode] = if exact {
                &[FilterMode::Nearest, FilterMode::Bilinear]
            } else {
                &[FilterMode::Bilinear]
            };
            for &filter in filters {
                let warp = warp.filter(filter);
                let desc = InterleavedDesc::new(USize2::new(out_w, out_h), format);
                let before = create_test_image(format, desc.size(), 100);
                let mut output = GpuImage::from_image(gpu, &before).unwrap();
                warp.apply_gpu(gpu, &input, &mut output);

                let mut expected = InterleavedImage::new_zeroed(desc);
                warp.apply_cpu(&image, &mut expected);
                assert_matches_cpu(
                    &output.to_image(gpu).unwrap(),
                    &expected,
                    &format!("{format} {filter:?} {warp:?}"),
                );
            }
        }
    }
}
