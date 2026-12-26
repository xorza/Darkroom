//! Blend packed channels in parallel, an RGBA pixel's four in lanes side by side.
//!
//! Match [`Sample::to_unit`] by dividing. Reciprocal multiplication differs for 126 byte values.
//! Round the alpha products and sum separately. Exact `Isa::div_full_scale` measured
//! 1.00–1.16× slower on a mobile AMD CPU because division overlaps the other arithmetic here.

use simd::{
    F32_LANES, F32x8, FullScale, I32_LANES, I32x8, Isa, Kernel, Mask8, U8_LANES, U8x32, U16_LANES,
    U16x16,
};

use crate::color::sample::Sample;
use crate::interleaved::row_groups;
use crate::ops::blend::{Blend, BlendMode};

/// `HAS_ALPHA` is whether the row's pixels are RGBA, whose fourth channel composes their color over
/// the destination's.
#[derive(Debug)]
pub(super) struct BlendRow<'a, T, const HAS_ALPHA: bool> {
    pub(super) params: Blend,
    pub(super) src: &'a [T],
    pub(super) dst: &'a mut [T],
}

impl<'a, T: Sample, const HAS_ALPHA: bool> BlendRow<'a, T, HAS_ALPHA> {
    pub(super) fn new(params: Blend, src: &'a [u8], dst: &'a mut [u8]) -> Self {
        Self {
            params,
            src: bytemuck::cast_slice(src),
            dst: bytemuck::cast_slice_mut(dst),
        }
    }
}

impl<const HAS_ALPHA: bool> Kernel for BlendRow<'_, u8, HAS_ALPHA> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        let splat = Splat::<_, HAS_ALPHA>::new(isa, self.params, u8::FULL_SCALE_F32);
        row_groups::zip_in_place::<u8, U8_LANES>(self.src, self.dst, |src, dst| {
            let (src, _) = src.as_chunks::<I32_LANES>();
            let (dst_octets, _) = dst.as_chunks::<I32_LANES>();
            let i0 = splat.blend_octets(isa, src[0], dst_octets[0], FullScale::U8);
            let i1 = splat.blend_octets(isa, src[1], dst_octets[1], FullScale::U8);
            let i2 = splat.blend_octets(isa, src[2], dst_octets[2], FullScale::U8);
            let i3 = splat.blend_octets(isa, src[3], dst_octets[3], FullScale::U8);
            isa.narrow_i32_to_u8([i0, i1, i2, i3]).store(dst);
        });
    }
}

impl<const HAS_ALPHA: bool> Kernel for BlendRow<'_, u16, HAS_ALPHA> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        let splat = Splat::<_, HAS_ALPHA>::new(isa, self.params, u16::FULL_SCALE_F32);
        row_groups::zip_in_place::<u16, U16_LANES>(self.src, self.dst, |src, dst| {
            let (s, d) = (isa.load_u16(src).widen(), isa.load_u16(dst).widen());
            let low = splat.blend_rounded(isa, s.low.to_f32(), d.low.to_f32(), FullScale::U16);
            let high = splat.blend_rounded(isa, s.high.to_f32(), d.high.to_f32(), FullScale::U16);
            low.narrow_u16(high).store(dst);
        });
    }
}

/// Eight samples a step. The full scale is one, so the reference's multiply by it is exact, and
/// `f32` storage keeps the blend as the clamp leaves it.
impl<const HAS_ALPHA: bool> Kernel for BlendRow<'_, f32, HAS_ALPHA> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        let splat = Splat::<_, HAS_ALPHA>::new(isa, self.params, f32::FULL_SCALE_F32);
        row_groups::zip_in_place::<f32, F32_LANES>(self.src, self.dst, |src, dst| {
            splat.blend(isa.load_f32(src), isa.load_f32(dst)).store(dst);
        });
    }
}

/// The blend's constants, splatted once per row, and the scalar reference, `Blend::color` or
/// `Blend::over`, on them.
#[derive(Debug, Clone, Copy)]
struct Splat<F: F32x8, const HAS_ALPHA: bool> {
    mode: BlendMode,
    alpha: F,
    zero: F,
    half: F,
    one: F,
    two: F,
    full_scale: F,
    /// Lanes 3 and 7, the alpha of each pixel of an RGBA row.
    alpha_lanes: F::Mask,
    /// The clamp's ends of `[0, 1]`: `high` is positive, as [`F32x8::min_positive`] asks.
    low: F,
    high: F,
}

impl<F: F32x8, const HAS_ALPHA: bool> Splat<F, HAS_ALPHA> {
    #[inline(always)]
    fn new<S: Isa<F32 = F>>(isa: S, params: Blend, full_scale: f32) -> Self {
        let zero = isa.splat_f32(0.0);
        Self {
            mode: params.mode,
            alpha: isa.splat_f32(params.alpha),
            zero,
            half: isa.splat_f32(0.5),
            one: isa.splat_f32(1.0),
            two: isa.splat_f32(2.0),
            full_scale: isa.splat_f32(full_scale),
            alpha_lanes: isa
                .load_f32(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
                .lanes_gt(zero),
            low: isa.splat_f32(params.clamp.low()),
            high: isa.splat_f32(params.clamp.high(1.0)),
        }
    }

    /// The blend of an integer row's samples of `scale`, normalized, scaled back and narrowed by
    /// [`Sample::from_f32`]'s rule, as the clamped round takes it.
    #[inline(always)]
    fn blend_rounded<S: Isa<F32 = F>>(self, isa: S, src: F, dst: F, scale: FullScale) -> S::I32 {
        let blended = self.blend(src / self.full_scale, dst / self.full_scale);
        isa.round_clamped_f32_to_i32(blended * self.full_scale, scale)
    }

    /// [`Self::blend_rounded`] of eight bytes of each row.
    #[inline(always)]
    fn blend_octets<S: Isa<F32 = F>>(
        self,
        isa: S,
        src: [u8; I32_LANES],
        dst: [u8; I32_LANES],
        scale: FullScale,
    ) -> S::I32 {
        let src = isa.load_u8_as_i32(&src).to_f32();
        let dst = isa.load_u8_as_i32(&dst).to_f32();
        self.blend_rounded(isa, src, dst, scale)
    }

    #[inline(always)]
    fn blend(self, src: F, dst: F) -> F {
        if HAS_ALPHA {
            self.over(src, dst)
        } else {
            self.mixed(self.blended(src, dst), dst, self.alpha)
        }
    }

    /// Two RGBA pixels, one in lanes 0–3 and one in lanes 4–7.
    #[inline(always)]
    fn over(self, src: F, dst: F) -> F {
        let src_alpha = src.spread_fourth() * self.alpha;
        let dst_alpha = dst.spread_fourth();
        let opaque = dst_alpha.lanes_eq(self.one);
        let union = src_alpha + dst_alpha * (self.one - src_alpha);
        let share = union.lanes_gt(self.zero).keep(src_alpha / union);
        let share = opaque.select(src_alpha, share);
        let blended = if self.mode == BlendMode::Normal {
            src
        } else {
            let blended = self.blended(src, dst);
            let on_backdrop = (self.one - dst_alpha) * src + dst_alpha * blended;
            opaque.select(blended, on_backdrop)
        };
        let alpha = opaque.select(self.one, union);
        self.alpha_lanes
            .select(alpha, self.mixed(blended, dst, share))
    }

    /// `BlendMode::formula`.
    #[inline(always)]
    fn blended(self, src: F, dst: F) -> F {
        match self.mode {
            BlendMode::Normal => src,
            BlendMode::Add => src + dst,
            BlendMode::Subtract => dst - src,
            BlendMode::Multiply => src * dst,
            BlendMode::Screen => self.one - (self.one - src) * (self.one - dst),
            BlendMode::Overlay => {
                let dark = self.two * src * dst;
                let light = self.one - self.two * (self.one - src) * (self.one - dst);
                dst.lanes_lt(self.half).select(dark, light)
            }
        }
    }

    /// `share` of `blended` over `dst`, held to the clamp. Match the reference's compare-select
    /// operand order so NaNs and signed zeros land on the same side of each clamp.
    #[inline(always)]
    fn mixed(self, blended: F, dst: F, share: F) -> F {
        let mixed = blended * share + dst * (self.one - share);
        self.low.max(mixed).min_positive(self.high)
    }
}
