//! The standard scene every case measures on: sky, drawn from fixed seeds so two runs time the
//! same work.

use common::{Rng, USize2, par};
use rayon::prelude::*;

use crate::color::color_format::{ColorFormat, SampleType};
use crate::color::sample::Sample;
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;

pub(crate) const FRAME: USize2 = USize2::new(6000, 4000);
pub(crate) const TILE: usize = 512;

/// `size` pixels of sky in `format` from `seed`: each color channel 0.1 plus white noise of
/// σ 0.01, one pixel in fifty a star up to 1 above it, clamped to `[0, 1]`; alpha opaque.
/// Each row draws from its own stream, so rows fill in parallel.
pub(crate) fn sky(format: ColorFormat, size: USize2, seed: u64) -> InterleavedImage {
    match format.sample_type {
        SampleType::U8 => typed_sky::<u8>(format, size, seed),
        SampleType::U16 => typed_sky::<u16>(format, size, seed),
        SampleType::F32 => typed_sky::<f32>(format, size, seed),
    }
}

fn typed_sky<T: Sample>(format: ColorFormat, size: USize2, seed: u64) -> InterleavedImage {
    let USize2 { width, height } = size;
    let channel_count = format.channel_count.count();
    let color_count = channel_count - usize::from(format.has_alpha());
    let mut samples = vec![T::FULL_SCALE; width * height * channel_count];
    par::chunks_mut(&mut samples, width * channel_count)
        .enumerate()
        .for_each(|(y, row)| {
            let mut rng = Rng::seeded((seed << 40) ^ y as u64);
            for pixel in row.chunks_exact_mut(channel_count) {
                let star = if rng.index(0..50) == 0 {
                    rng.unit_f32()
                } else {
                    0.0
                };
                for sample in &mut pixel[..color_count] {
                    let value = 0.1 + 0.01 * rng.standard_normal() as f32 + star;
                    *sample = T::from_unit(value.clamp(0.0, 1.0));
                }
            }
        });
    InterleavedImage::from_samples(InterleavedDesc::new(size, format), samples)
}
