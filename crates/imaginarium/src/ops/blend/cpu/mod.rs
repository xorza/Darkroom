mod blend_row;

use common::par;
use rayon::prelude::*;
use simd::IsaTier;

use crate::color::color_format::{ColorFormat, SampleType};
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::ops::blend::Blend;
use crate::ops::blend::cpu::blend_row::BlendRow;

/// The vector kernel of a format, picked once per image: every format has one, by sample type
/// and whether its pixels have an alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BlendKernel {
    sample_type: SampleType,
    has_alpha: bool,
}

impl BlendKernel {
    pub(super) const fn of(format: ColorFormat) -> Self {
        Self {
            sample_type: format.sample_type,
            has_alpha: format.has_alpha(),
        }
    }

    #[inline]
    pub(super) fn blend_row(self, tier: IsaTier, params: Blend, src: &[u8], dst: &mut [u8]) {
        macro_rules! blend {
            ($sample:ty, $has_alpha:literal) => {
                tier.run(BlendRow::<$sample, $has_alpha>::new(params, src, dst))
            };
        }
        match (self.sample_type, self.has_alpha) {
            (SampleType::U8, false) => blend!(u8, false),
            (SampleType::U8, true) => blend!(u8, true),
            (SampleType::U16, false) => blend!(u16, false),
            (SampleType::U16, true) => blend!(u16, true),
            (SampleType::F32, false) => blend!(f32, false),
            (SampleType::F32, true) => blend!(f32, true),
        }
    }
}

/// Blends `src` over `dst` in place, both sharing a descriptor.
pub(super) fn apply(params: Blend, src: &InterleavedImage, dst: &mut InterleavedImage) {
    apply_on(IsaTier::widest(), params, src, dst);
}

fn apply_on(tier: IsaTier, params: Blend, src: &InterleavedImage, dst: &mut InterleavedImage) {
    src.desc().assert_same(dst.desc(), "src/dst");

    let kernel = BlendKernel::of(src.desc().color_format());
    let stride = src.desc().row_byte_len();
    let src_bytes = src.bytes();

    par::chunks_mut(dst.bytes_mut(), stride)
        .enumerate()
        .for_each(|(y, dst_row)| {
            kernel.blend_row(tier, params, &src_bytes[y * stride..][..stride], dst_row);
        });
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::color::color_format::{ColorFormat, SampleType};
    use crate::color::sample::Sample;
    use crate::ops::blend::Blend;

    /// The scalar reference over one packed row pair of `format`, which the tests hold every
    /// kernel to.
    pub(crate) fn scalar_row(params: Blend, format: ColorFormat, src: &[u8], dst: &mut [u8]) {
        match format.sample_type {
            SampleType::U8 => typed_row::<u8>(params, format, src, dst),
            SampleType::U16 => typed_row::<u16>(params, format, src, dst),
            SampleType::F32 => typed_row::<f32>(params, format, src, dst),
        }
    }

    /// Each value normalized, blended, scaled back and narrowed by the crate's rounding rule, which
    /// saturates an integer to its full scale and keeps an `f32`, a NaN included.
    fn typed_row<T: Sample>(params: Blend, format: ColorFormat, src: &[u8], dst: &mut [u8]) {
        let src: &[T] = bytemuck::cast_slice(src);
        let dst: &mut [T] = bytemuck::cast_slice_mut(dst);
        let narrowed = |value: f32| T::from_f32(value * T::FULL_SCALE_F32);
        if format.has_alpha() {
            let (src, _) = src.as_chunks::<4>();
            let (dst, _) = dst.as_chunks_mut::<4>();
            for (src, dst) in src.iter().zip(dst) {
                *dst = params
                    .over(src.map(T::to_unit), dst.map(T::to_unit))
                    .map(narrowed);
            }
        } else {
            for (src, dst) in src.iter().zip(dst) {
                *dst = narrowed(params.color(src.to_unit(), dst.to_unit()));
            }
        }
    }
}

#[cfg(test)]
mod tests;
