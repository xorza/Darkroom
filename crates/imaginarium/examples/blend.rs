#![cfg_attr(
    feature = "wgpu",
    expect(
        clippy::print_stdout,
        reason = "an example reports what it did on stdout"
    )
)]

mod shared;

#[cfg(feature = "wgpu")]
use imaginarium::InterleavedImage;
use imaginarium::{Blend, BlendMode};
use shared::{load_lena_rgba_u8, print_image_info, save_image};

fn main() {
    let src = load_lena_rgba_u8();
    print_image_info("Source", &src);

    let mut output = src.clone();
    Blend::new(BlendMode::Screen, 0.5).apply_cpu(&src, &mut output);
    save_image(&output, "blend_cpu.png");

    #[cfg(feature = "wgpu")]
    on_gpu(&src);
}

#[cfg(feature = "wgpu")]
fn on_gpu(src: &InterleavedImage) {
    use imaginarium::{Gpu, GpuImage};

    let Ok(gpu) = Gpu::new() else {
        println!("no GPU available, skipping the GPU example");
        return;
    };

    let src_gpu = GpuImage::from_image(&gpu, src).expect("upload");
    let mut output_gpu = src_gpu.clone_buffer(&gpu).expect("copy");
    Blend::new(BlendMode::Screen, 0.5).apply_gpu(&gpu, &src_gpu, &mut output_gpu);

    save_image(&output_gpu.to_image(&gpu).unwrap(), "blend_gpu.png");
}
