use bytemuck::{Pod, Zeroable};

use crate::gpu::Gpu;
use crate::gpu::compute_kernel::{ComputeKernel, KernelJob, OutputStart};
use crate::gpu::gpu_image::GpuImage;
use crate::gpu::packed_layout::PackedLayout;
use crate::ops::blend::Blend;

pub(super) fn apply(params: Blend, gpu: &Gpu, src: &GpuImage, dst: &mut GpuImage) {
    src.desc.assert_same(dst.desc, "src/dst");

    let uniform = Params {
        // `BlendMode` is `#[repr(u8)]`; the shader's mode contract depends on this order.
        mode: params.mode as u32,
        alpha: params.alpha,
        clamp: params.clamp.shader_code(),
        _pad: 0,
        layout: PackedLayout::new(src.desc),
    };
    let kernel = gpu
        .kernels
        .blend
        .get_or_init(|| ComputeKernel::new(gpu, "blend", include_str!("../blend.wgsl"), 2));
    kernel.run(
        gpu,
        KernelJob {
            params: bytemuck::bytes_of(&uniform),
            buffers: &[src.read_buffer(), dst.write_buffer()],
            // The shader takes an RGBA image by the pixel.
            invocations: if src.desc.color_format().has_alpha() {
                u32::try_from(src.desc.size().pixel_count())
                    .expect("a GpuImage's pixels are fewer than its bytes, a u32")
            } else {
                uniform.layout.words()
            },
            output: OutputStart::AsIs,
        },
    );
}

/// The shader's `Params`, the clamp by its shader code.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Params {
    mode: u32,
    alpha: f32,
    clamp: u32,
    _pad: u32,
    layout: PackedLayout,
}

#[cfg(test)]
mod tests;
