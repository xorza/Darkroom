//! [`GatherBilinear`]: the bilinear warp of one output row of RGB or RGBA pixels, eight
//! pixels and one channel a vector: each lane finds its position and taps as the scalar
//! reference does, and gathers them.

use common::USize2;
use simd::{F32_LANES, F32x8, FullScale, I32x8, Isa, Kernel, Mask, Mask8, U8_LANES};

use crate::color::sample::Sample;
use crate::interleaved::row_groups;
use crate::ops::affine_warp::cpu::packed_source::PackedSource;
use crate::ops::affine_warp::cpu::source_map::SourceMap;

#[derive(Debug)]
pub(super) struct GatherBilinear<'a, T, const N: usize> {
    pub(super) source: PackedSource<'a, T>,
    pub(super) map: SourceMap,
    pub(super) y: usize,
    pub(super) row: &'a mut [T],
}

impl Kernel for GatherBilinear<'_, u8, 4> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        let Self {
            source,
            map,
            y,
            row,
        } = self;
        let row_map = RowMap::new(isa, source.size, map, y);
        row_groups::fill::<u8, { 4 * U8_LANES }>(row, |group, out| {
            let pixels = source.pixels;
            let b0 = block_u8::<S, 4>(isa, pixels, row_map, group, 0);
            let b1 = block_u8::<S, 4>(isa, pixels, row_map, group, 1);
            let b2 = block_u8::<S, 4>(isa, pixels, row_map, group, 2);
            let b3 = block_u8::<S, 4>(isa, pixels, row_map, group, 3);
            let channels = [
                isa.narrow_i32_to_u8([b0[0], b1[0], b2[0], b3[0]]),
                isa.narrow_i32_to_u8([b0[1], b1[1], b2[1], b3[1]]),
                isa.narrow_i32_to_u8([b0[2], b1[2], b2[2], b3[2]]),
                isa.narrow_i32_to_u8([b0[3], b1[3], b2[3], b3[3]]),
            ];
            isa.store_interleaved_u8(channels, out);
        });
    }
}

impl Kernel for GatherBilinear<'_, u8, 3> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        let Self {
            source,
            map,
            y,
            row,
        } = self;
        let row_map = RowMap::new(isa, source.size, map, y);
        row_groups::fill::<u8, { 3 * U8_LANES }>(row, |group, out| {
            let pixels = source.pixels;
            let b0 = block_u8::<S, 3>(isa, pixels, row_map, group, 0);
            let b1 = block_u8::<S, 3>(isa, pixels, row_map, group, 1);
            let b2 = block_u8::<S, 3>(isa, pixels, row_map, group, 2);
            let b3 = block_u8::<S, 3>(isa, pixels, row_map, group, 3);
            let channels = [
                isa.narrow_i32_to_u8([b0[0], b1[0], b2[0], b3[0]]),
                isa.narrow_i32_to_u8([b0[1], b1[1], b2[1], b3[1]]),
                isa.narrow_i32_to_u8([b0[2], b1[2], b2[2], b3[2]]),
            ];
            isa.store_interleaved_u8(channels, out);
        });
    }
}

#[inline(always)]
fn block_u8<S: Isa, const N: usize>(
    isa: S,
    pixels: &[u8],
    row_map: RowMap<S>,
    group: usize,
    block: usize,
) -> [S::I32; N] {
    let taps = row_map.taps(isa, group * U8_LANES + block * F32_LANES);
    let mixed = u8::mixed::<S, N>(isa, pixels, taps);
    let mut ints = [isa.splat_i32(0); N];
    for (ints, mixed) in ints.iter_mut().zip(mixed) {
        *ints = isa.round_clamped_f32_to_i32(mixed, FullScale::U8);
    }
    ints
}

#[inline(always)]
fn byte_of<V: I32x8>(word: V, k: usize, byte: V) -> V {
    match k {
        0 => word & byte,
        1 => word.shift_right::<8>() & byte,
        2 => word.shift_right::<16>() & byte,
        _ => word.shift_right::<24>(),
    }
}

macro_rules! eight_pixel_kernel {
    ($sample:ty, $channels:literal) => {
        impl Kernel for GatherBilinear<'_, $sample, $channels> {
            type Output = ();

            #[inline(always)]
            fn run<S: Isa>(self, isa: S) {
                eight_pixels::<S, $sample, $channels, { $channels * F32_LANES }>(isa, self);
            }
        }
    };
}

eight_pixel_kernel!(u16, 3);
eight_pixel_kernel!(u16, 4);
eight_pixel_kernel!(f32, 3);
eight_pixel_kernel!(f32, 4);

/// [`GatherBilinear`] eight pixels, `G` samples, a step, the channels narrowed and stored
/// interleaved.
#[inline(always)]
fn eight_pixels<S: Isa, T: EightPixels, const N: usize, const G: usize>(
    isa: S,
    kernel: GatherBilinear<'_, T, N>,
) {
    debug_assert_eq!(G, N * F32_LANES, "a group is eight pixels");
    let GatherBilinear {
        source,
        map,
        y,
        row,
    } = kernel;
    let row_map = RowMap::new(isa, source.size, map, y);
    row_groups::fill::<T, G>(row, |group, out| {
        let taps = row_map.taps(isa, group * F32_LANES);
        T::store::<S, N, G>(isa, T::mixed::<S, N>(isa, source.pixels, taps), out);
    });
}

/// The alpha of a pixel that has one, mixed first: the color channels take the shares it gives.
const ALPHA: usize = 3;

/// Gathers taps inline and mixes one channel at a time: closures can leave gathers out of
/// line and arrays of two-register NEON vectors spill to the stack, both several times
/// slower.
trait Gathered: Sample {
    fn mixed<S: Isa, const N: usize>(isa: S, pixels: &[Self], taps: Taps<S>) -> [S::F32; N];
}

trait EightPixels: Gathered + Default {
    fn store<S: Isa, const N: usize, const G: usize>(
        isa: S,
        mixed: [S::F32; N],
        out: &mut [Self; G],
    );
}

/// A pixel's channels are the bytes of one four-byte gather from its first: past an RGB pixel's
/// third, the next pixel's first, or nothing at the end of the image.
impl Gathered for u8 {
    #[inline(always)]
    fn mixed<S: Isa, const N: usize>(isa: S, pixels: &[Self], taps: Taps<S>) -> [S::F32; N] {
        let (stride, byte) = (isa.splat_i32(N as i32), isa.splat_i32(0xFF));
        let w00 = isa.gather_u32_le(pixels, taps.idx[0] * stride, taps.valid[0]);
        let w10 = isa.gather_u32_le(pixels, taps.idx[1] * stride, taps.valid[1]);
        let w01 = isa.gather_u32_le(pixels, taps.idx[2] * stride, taps.valid[2]);
        let w11 = isa.gather_u32_le(pixels, taps.idx[3] * stride, taps.valid[3]);
        let mut mixed = [isa.splat_f32(0.0); N];
        let mut fractions = taps.fractions(isa);
        for k in (0..N).rev() {
            let values = [
                byte_of(w00, k, byte).to_f32(),
                byte_of(w10, k, byte).to_f32(),
                byte_of(w01, k, byte).to_f32(),
                byte_of(w11, k, byte).to_f32(),
            ];
            mixed[k] = fractions.mix(values);
            if k == ALPHA {
                fractions = fractions.over_alpha(values);
            }
        }
        mixed
    }
}

impl Gathered for u16 {
    #[inline(always)]
    fn mixed<S: Isa, const N: usize>(isa: S, pixels: &[Self], taps: Taps<S>) -> [S::F32; N] {
        let stride = isa.splat_i32(N as i32);
        let top =
            isa.gather_pair_u16::<N>(pixels, taps.idx[0] * stride, taps.valid[0], taps.valid[1]);
        let bottom =
            isa.gather_pair_u16::<N>(pixels, taps.idx[2] * stride, taps.valid[2], taps.valid[3]);
        let mut mixed = [isa.splat_f32(0.0); N];
        let mut fractions = taps.fractions(isa);
        for k in (0..N).rev() {
            let values = [
                top[k].to_f32(),
                top[N + k].to_f32(),
                bottom[k].to_f32(),
                bottom[N + k].to_f32(),
            ];
            mixed[k] = fractions.mix(values);
            if k == ALPHA {
                fractions = fractions.over_alpha(values);
            }
        }
        mixed
    }
}

impl EightPixels for u16 {
    #[inline(always)]
    fn store<S: Isa, const N: usize, const G: usize>(
        isa: S,
        mixed: [S::F32; N],
        out: &mut [Self; G],
    ) {
        let mut ints = [isa.splat_i32(0); N];
        for (ints, mixed) in ints.iter_mut().zip(mixed) {
            *ints = isa.round_clamped_f32_to_i32(mixed, FullScale::U16);
        }
        isa.store_interleaved_u16::<N, G>(ints, out);
    }
}

impl Gathered for f32 {
    #[inline(always)]
    fn mixed<S: Isa, const N: usize>(isa: S, pixels: &[Self], taps: Taps<S>) -> [S::F32; N] {
        let stride = isa.splat_i32(N as i32);
        let top =
            isa.gather_pair_f32::<N>(pixels, taps.idx[0] * stride, taps.valid[0], taps.valid[1]);
        let bottom =
            isa.gather_pair_f32::<N>(pixels, taps.idx[2] * stride, taps.valid[2], taps.valid[3]);
        let mut mixed = [isa.splat_f32(0.0); N];
        let mut fractions = taps.fractions(isa);
        for k in (0..N).rev() {
            let values = [top[k], top[N + k], bottom[k], bottom[N + k]];
            mixed[k] = fractions.mix(values);
            if k == ALPHA {
                fractions = fractions.over_alpha(values);
            }
        }
        mixed
    }
}

impl EightPixels for f32 {
    #[inline(always)]
    fn store<S: Isa, const N: usize, const G: usize>(
        isa: S,
        mixed: [S::F32; N],
        out: &mut [Self; G],
    ) {
        isa.store_interleaved_f32::<N, G>(mixed, out);
    }
}

/// One output row's constants for [`Taps`]: the map's row-invariant terms, splatted, and the
/// image's bounds.
#[derive(Debug, Clone, Copy)]
struct RowMap<S: Isa> {
    across_x: S::F32,
    across_y: S::F32,
    row_x: S::F32,
    row_y: S::F32,
    translation_x: S::F32,
    translation_y: S::F32,
    half: S::F32,
    centres: S::F32,
    minus_one: S::F32,
    minus_two: S::F32,
    width: S::F32,
    width_less_one: S::F32,
    height: S::F32,
    height_less_one: S::F32,
    width_i32: S::I32,
    one_i32: S::I32,
}

impl<S: Isa> RowMap<S> {
    #[inline(always)]
    fn new(isa: S, size: USize2, map: SourceMap, y: usize) -> Self {
        let py = y as f32 + 0.5;
        let (width, height) = (size.width as f32, size.height as f32);
        Self {
            across_x: isa.splat_f32(map.x_axis.x),
            across_y: isa.splat_f32(map.x_axis.y),
            row_x: isa.splat_f32(map.y_axis.x * py),
            row_y: isa.splat_f32(map.y_axis.y * py),
            translation_x: isa.splat_f32(map.translation.x),
            translation_y: isa.splat_f32(map.translation.y),
            half: isa.splat_f32(0.5),
            centres: isa.load_f32(&[0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5]),
            minus_one: isa.splat_f32(-1.0),
            minus_two: isa.splat_f32(-2.0),
            width: isa.splat_f32(width),
            width_less_one: isa.splat_f32(width - 1.0),
            height: isa.splat_f32(height),
            height_less_one: isa.splat_f32(height - 1.0),
            width_i32: isa.splat_i32(i32::try_from(size.width).unwrap()),
            one_i32: isa.splat_i32(1),
        }
    }

    /// The taps of output pixels `x` to `x + 7` of the row.
    ///
    /// A tap is in the image where its integer position is, compared as the floored float: a
    /// NaN or a position past `i32` lies outside, as for the reference, whose cast saturates
    /// it (a NaN's weights make the pixel NaN either way). The index comes from the floor
    /// clamped to one pixel around the image, so the cast is exact and matters only where
    /// the tap is in the image.
    #[inline(always)]
    fn taps(self, isa: S, x: usize) -> Taps<S> {
        let px = isa.splat_f32(x as f32) + self.centres;
        let sx = self.across_x * px + self.row_x + self.translation_x - self.half;
        let sy = self.across_y * px + self.row_y + self.translation_y - self.half;
        let (floor_x, floor_y) = (sx.floor(), sy.floor());
        let x0 = floor_x
            .lanes_gt(self.minus_one)
            .and(floor_x.lanes_lt(self.width));
        let x1 = floor_x
            .lanes_gt(self.minus_two)
            .and(floor_x.lanes_lt(self.width_less_one));
        let y0 = floor_y
            .lanes_gt(self.minus_one)
            .and(floor_y.lanes_lt(self.height));
        let y1 = floor_y
            .lanes_gt(self.minus_two)
            .and(floor_y.lanes_lt(self.height_less_one));
        let col = floor_x.max(self.minus_one).min(self.width).to_i32();
        let row = floor_y.max(self.minus_one).min(self.height).to_i32();
        let idx00 = row * self.width_i32 + col;
        let idx01 = idx00 + self.width_i32;
        Taps {
            idx: [idx00, idx00 + self.one_i32, idx01, idx01 + self.one_i32],
            valid: [x0.and(y0), x1.and(y0), x0.and(y1), x1.and(y1)],
            fx: sx - floor_x,
            fy: sy - floor_y,
        }
    }
}

/// The bilinear taps of eight output pixels, `(x₀, y₀)`, `(x₀ + 1, y₀)`, `(x₀, y₀ + 1)` and
/// `(x₀ + 1, y₀ + 1)`, each a pixel index and whether it lies in the image, and the
/// fractions.
#[derive(Debug, Clone, Copy)]
struct Taps<S: Isa> {
    idx: [S::I32; 4],
    valid: [Mask<S>; 4],
    fx: S::F32,
    fy: S::F32,
}

impl<S: Isa> Taps<S> {
    #[inline(always)]
    fn fractions(self, isa: S) -> Fractions<S> {
        Fractions {
            top: self.fx,
            bottom: self.fx,
            down: self.fy,
            zero: isa.splat_f32(0.0),
            one: isa.splat_f32(1.0),
        }
    }
}

/// The share of the second tap of the top pair, of the bottom pair, and of the bottom pair in the
/// pixel.
#[derive(Debug, Clone, Copy)]
struct Fractions<S: Isa> {
    top: S::F32,
    bottom: S::F32,
    down: S::F32,
    zero: S::F32,
    one: S::F32,
}

impl<S: Isa> Fractions<S> {
    /// The bilinear mix of one channel's four tap values, across then down.
    #[inline(always)]
    fn mix(self, values: [S::F32; 4]) -> S::F32 {
        let [c00, c10, c01, c11] = values;
        self.lerp(
            self.lerp(c00, c10, self.top),
            self.lerp(c01, c11, self.bottom),
            self.down,
        )
    }

    /// The fractions of the color of the taps whose alphas are `values`, as the scalar reference
    /// weighs it.
    #[inline(always)]
    fn over_alpha(self, values: [S::F32; 4]) -> Self {
        let [a00, a10, a01, a11] = values;
        let top = self.lerp(a00, a10, self.top);
        let bottom = self.lerp(a01, a11, self.bottom);
        let alpha = self.lerp(top, bottom, self.down);
        Self {
            top: self.share(a00, a10, self.top, top),
            bottom: self.share(a01, a11, self.bottom, bottom),
            down: self.share(top, bottom, self.down, alpha),
            ..self
        }
    }

    /// `a · (1 − t) + b · t`, as the scalar reference's `mix`.
    #[inline(always)]
    fn lerp(self, a: S::F32, b: S::F32, t: S::F32) -> S::F32 {
        a * (self.one - t) + b * t
    }

    /// The scalar reference's `share`.
    #[inline(always)]
    fn share(self, a: S::F32, b: S::F32, t: S::F32, mixed: S::F32) -> S::F32 {
        let differ = a.lanes_lt(b).or(a.lanes_gt(b));
        let weighed = differ.and(mixed.lanes_gt(self.zero));
        let negative = a.lanes_lt(self.zero).or(b.lanes_lt(self.zero));
        negative.select(t, weighed.select(b * t / mixed, t))
    }
}
