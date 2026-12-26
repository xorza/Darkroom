use bytemuck::{Pod, Zeroable};

use crate::gpu::Gpu;
use crate::gpu::compute_kernel::{ComputeKernel, KernelJob, OutputStart};
use crate::gpu::gpu_image::GpuImage;
use crate::gpu::packed_layout::PackedLayout;
use crate::ops::contrast_brightness::ContrastBrightness;
use crate::ops::contrast_brightness::channel_affine::ChannelAffine;

pub(super) fn apply(params: ContrastBrightness, gpu: &Gpu, image: &mut GpuImage) {
    let format = image.desc.color_format();
    let affine = ChannelAffine::new(params, format);
    let uniform = Params {
        scale: affine.scale,
        offset: affine.offset,
        max: format.sample_type.full_scale(),
        clamp: params.clamp.shader_code(),
        layout: PackedLayout::new(image.desc),
    };
    let kernel = gpu.kernels.contrast_brightness.get_or_init(|| {
        ComputeKernel::new(
            gpu,
            "contrast_brightness",
            include_str!("../contrast_brightness.wgsl"),
            1,
        )
    });
    kernel.run(
        gpu,
        KernelJob {
            params: bytemuck::bytes_of(&uniform),
            buffers: &[image.write_buffer()],
            invocations: uniform.layout.words(),
            output: OutputStart::AsIs,
        },
    );
}

/// The shader's `Params`: the CPU's affine, value for value, and the clamp by its shader code.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Params {
    scale: f32,
    offset: f32,
    max: f32,
    clamp: u32,
    layout: PackedLayout,
}

#[cfg(test)]
mod tests;
