use bytemuck::{Pod, Zeroable};
use glam::{UVec2, Vec2};

use crate::gpu::Gpu;
use crate::gpu::compute_kernel::{ComputeKernel, KernelJob, OutputStart};
use crate::gpu::gpu_image::GpuImage;
use crate::ops::affine_warp::{AffineWarp, FilterMode};

pub(super) fn apply(params: &AffineWarp, gpu: &Gpu, input: &GpuImage, output: &mut GpuImage) {
    let (input_desc, output_desc) = (input.desc, output.desc);
    assert_eq!(
        input_desc.color_format(),
        output_desc.color_format(),
        "input/output color format mismatch"
    );
    let format = input_desc.color_format();
    let inv = params.inverse();
    let extent = |value: usize| u32::try_from(value).expect("a GpuImage extent fits a u32");

    let uniform = Params {
        inv_matrix: inv.matrix2.to_cols_array(),
        inv_translation: inv.translation,
        input_size: UVec2::new(
            extent(input_desc.size().width),
            extent(input_desc.size().height),
        ),
        output_size: UVec2::new(
            extent(output_desc.size().width),
            extent(output_desc.size().height),
        ),
        channel_count: extent(format.channel_count.count()),
        sample_byte_len: extent(format.sample_type.byte_len()),
        filter_mode: match params.filter {
            FilterMode::Nearest => 0,
            FilterMode::Bilinear => 1,
        },
        _pad: 0,
    };
    let kernel = gpu
        .kernels
        .affine_warp
        .get_or_init(|| ComputeKernel::new(gpu, "affine_warp", include_str!("../shader.wgsl"), 2));
    kernel.run(
        gpu,
        KernelJob {
            params: bytemuck::bytes_of(&uniform),
            buffers: &[input.read_buffer(), output.write_buffer()],
            invocations: extent(output_desc.size().width * output_desc.size().height),
            // Sub-word elements are ORed into the output.
            output: if format.sample_type.byte_len() < 4 {
                OutputStart::Zeroed
            } else {
                OutputStart::AsIs
            },
        },
    );
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Params {
    /// Column-major, as WGSL's `mat2x2`.
    inv_matrix: [f32; 4],
    inv_translation: Vec2,
    input_size: UVec2,
    output_size: UVec2,
    channel_count: u32,
    sample_byte_len: u32,
    filter_mode: u32,
    _pad: u32,
}

#[cfg(test)]
mod tests;
