//! The blend cases, over all nine formats: each row kernel on one row pair in every mode, and the
//! op on the standard frame on each backend.

use std::hint::black_box;
#[cfg(feature = "wgpu")]
use std::time::Duration;

use criterion::{BenchmarkId, Criterion};

use common::bench::{self, Kind, Scale};
use common::{IntrospectEnum, USize2};

use crate::bench::fixture::{self, Backends, BenchBackend, Variant};
use crate::bench::scene::{self, FRAME};
use crate::color::color_format::ColorFormat;
#[cfg(feature = "wgpu")]
use crate::gpu::gpu_image::GpuImage;
use crate::ops::blend::cpu::BlendKernel;
use crate::ops::blend::{Blend, BlendMode, cpu};

/// A partial mix, so neither layer passes through unchanged.
const ALPHA: f32 = 0.5;

/// The slowest GPU case's iteration on a mobile AMD iGPU (RGBA f32, 468 ms); the round trip copies
/// the frame to the device and back.
#[cfg(feature = "wgpu")]
const GPU_ITERATION: Duration = Duration::from_millis(470);

/// `atomic/blend/cpu/<variant>/<mode>/<format>`: one row pair of the standard frame in every mode,
/// through the scalar reference and the format's kernel on each tier this CPU has, onto a fresh
/// copy of the lower one each iteration. Per pixel, reading both rows.
pub(crate) fn atomic(c: &mut Criterion) {
    let mut group = Kind::Atomic.group(c, "blend", Scale::Micros);
    for format in ColorFormat::ALL {
        let mut layers = None;
        let bytes = FRAME.width * format.byte_len();
        group.throughput(fixture::throughput(FRAME.width, 2 * format.byte_len()));
        let kernel = BlendKernel::of(format);
        for &mode in BlendMode::ALL {
            let params = Blend::new(mode, ALPHA);
            for variant in Variant::all(Some(kernel)) {
                let input = format!(
                    "{}/{}",
                    fixture::variant_id(mode),
                    fixture::format_id(format)
                );
                group.bench_function(
                    BenchmarkId::new(BenchBackend::Cpu.case(variant.id()), input),
                    |b| {
                        let [src, dst] = layers.get_or_insert_with(|| {
                            [1, 2].map(|seed| scene::sky(format, USize2::new(FRAME.width, 1), seed))
                        });
                        let src = src.bytes();
                        if let Variant::Kernel { kernel, tier } = variant {
                            b.iter_batched_ref(
                                || dst.clone(),
                                |dst| {
                                    let dst = black_box(dst.bytes_mut());
                                    kernel.blend_row(tier, params, black_box(src), dst);
                                },
                                bench::fresh_copies(bytes),
                            );
                        } else {
                            b.iter_batched_ref(
                                || dst.clone(),
                                |dst| {
                                    let dst = black_box(dst.bytes_mut());
                                    cpu::internals::scalar_row(params, format, black_box(src), dst);
                                },
                                bench::fresh_copies(bytes),
                            );
                        }
                    },
                );
            }
        }
    }
    group.finish();
}

/// `integration/blend/<backend>/<format>`: the op on two standard frames in the default mode,
/// which the modes' atomic cases compare against. On the CPU onto a fresh copy of the lower one
/// each iteration; on the GPU the uploads, the op and the readback. Per pixel, reading both
/// frames.
pub(crate) fn integration(c: &mut Criterion, backends: &Backends) {
    let mut group = Kind::Integration.group(c, "blend", Scale::Millis);
    let params = Blend::new(BlendMode::default(), ALPHA);
    for format in ColorFormat::ALL {
        let mut layers = None;
        let pixels = FRAME.pixel_count();
        group.throughput(fixture::throughput(pixels, 2 * format.byte_len()));
        for backend in backends.all() {
            match backend {
                BenchBackend::Cpu => Scale::Millis,
                #[cfg(feature = "wgpu")]
                BenchBackend::Gpu => Scale::Slow {
                    iteration: GPU_ITERATION,
                },
            }
            .apply(&mut group);
            let id = BenchmarkId::new(backend.id(), fixture::format_id(format));
            group.bench_function(id, |b| {
                let [src, dst] = layers
                    .get_or_insert_with(|| [1, 2].map(|seed| scene::sky(format, FRAME, seed)));
                match backend {
                    BenchBackend::Cpu => b.iter_batched_ref(
                        || dst.clone(),
                        |dst| params.apply_cpu(black_box(src), black_box(dst)),
                        bench::fresh_copies(pixels * format.byte_len()),
                    ),
                    #[cfg(feature = "wgpu")]
                    BenchBackend::Gpu => {
                        let gpu = backends.gpu();
                        b.iter_with_large_drop(|| {
                            let top = GpuImage::from_image(gpu, src).unwrap();
                            let mut bottom = GpuImage::from_image(gpu, dst).unwrap();
                            params.apply_gpu(gpu, &top, &mut bottom);
                            bottom.to_image(gpu).unwrap()
                        });
                    }
                }
            });
        }
    }
    group.finish();
}
