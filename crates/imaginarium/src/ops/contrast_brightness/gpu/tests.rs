use crate::color::color_format::ColorFormat;
use crate::gpu::gpu_image::GpuImage;
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::ops::clamp::Clamp;
use crate::ops::contrast_brightness::ContrastBrightness;
use crate::test_internals::create_test_image;
use crate::test_internals::gpu::test_gpu;
use crate::test_internals::image_diff::assert_matches_cpu;
use common::{IntrospectEnum, USize2};

/// Every format under the identity, a contrast and brightness that saturate part of the range,
/// and a pure brightness shift, each under every clamp, against the CPU reference, floats past both
/// ends of the range among them, in place on a fresh upload.
#[test]
fn gpu_matches_cpu() {
    let gpu = test_gpu();
    let past_the_range = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(4, 1), ColorFormat::MONO_F32),
        bytemuck::cast_slice(&[-1.0_f32, 0.0, 1.0, 2.0]).to_vec(),
    )
    .unwrap();
    let images = ColorFormat::ALL
        .map(|format| create_test_image(format, USize2::new(13, 5), 7))
        .into_iter()
        .chain([past_the_range]);
    for image in images {
        let format = image.desc().color_format();
        for params in [
            ContrastBrightness::new(1.0, 0.0),
            ContrastBrightness::new(1.7, -0.15),
            ContrastBrightness::new(0.6, 0.2),
        ]
        .into_iter()
        .flat_map(|params| Clamp::ALL.iter().map(move |&clamp| params.clamp(clamp)))
        {
            let mut output = GpuImage::from_image(gpu, &image).unwrap();
            params.apply_gpu(gpu, &mut output);

            let mut expected = image.clone();
            params.apply_cpu(&mut expected);
            assert_matches_cpu(
                &output.to_image(gpu).unwrap(),
                &expected,
                &format!("{format} {params:?}"),
            );
        }
    }
}
