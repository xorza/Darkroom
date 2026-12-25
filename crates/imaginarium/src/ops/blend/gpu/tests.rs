use common::{IntrospectEnum, USize2};

use crate::color::color_format::ColorFormat;
use crate::gpu::gpu_image::GpuImage;
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::ops::blend::{Blend, BlendMode};
use crate::ops::clamp::Clamp;
use crate::test_internals::create_test_image;
use crate::test_internals::gpu::test_gpu;
use crate::test_internals::image_diff::assert_matches_cpu;

/// Every format, mode, clamp and a spread of alphas against the CPU reference, floats past both
/// ends of the range among them. One kernel serves
/// every dispatch, so state kept from an earlier run shows up as a later mismatch.
#[test]
fn gpu_matches_cpu() {
    let gpu = test_gpu();
    let past_the_range = |rotation| {
        let mut samples = [-1.0_f32, 0.0, 1.0, 2.0];
        samples.rotate_left(rotation);
        InterleavedImage::new_with_data(
            InterleavedDesc::new(USize2::new(4, 1), ColorFormat::MONO_F32),
            bytemuck::cast_slice(&samples).to_vec(),
        )
        .unwrap()
    };
    let layers = ColorFormat::ALL
        .map(|format| [0, 100].map(|seed| create_test_image(format, USize2::new(13, 5), seed)))
        .into_iter()
        .chain([[past_the_range(0), past_the_range(1)]]);
    for [src_cpu, dst_cpu] in layers {
        let format = src_cpu.desc().color_format();
        let src = GpuImage::from_image(gpu, &src_cpu).unwrap();
        for (mode, clamp) in BlendMode::ALL
            .iter()
            .flat_map(|&mode| Clamp::ALL.iter().map(move |&clamp| (mode, clamp)))
        {
            for alpha in [0.0, 0.35, 1.0] {
                let params = Blend::new(mode, alpha).clamp(clamp);
                let mut output = GpuImage::from_image(gpu, &dst_cpu).unwrap();
                params.apply_gpu(gpu, &src, &mut output);

                let mut expected = dst_cpu.clone();
                params.apply_cpu(&src_cpu, &mut expected);
                assert_matches_cpu(
                    &output.to_image(gpu).unwrap(),
                    &expected,
                    &format!("{format} {mode:?} {clamp:?} alpha {alpha}"),
                );
            }
        }
    }
}
