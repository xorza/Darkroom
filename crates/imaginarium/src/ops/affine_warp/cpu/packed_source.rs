//! [`PackedSource`]: the input image a transform samples.

use std::array;

use common::USize2;
use glam::{USizeVec2, Vec2};

use crate::color::sample::Sample;
use crate::interleaved::interleaved_image::InterleavedImage;

/// The input image a transform samples: its pixels in row-major order, each its `N`
/// channels of `T` side by side.
#[derive(Debug, Clone, Copy)]
pub(super) struct PackedSource<'a, T> {
    pub(super) pixels: &'a [T],
    pub(super) size: USize2,
}

impl<'a, T: Sample> PackedSource<'a, T> {
    pub(super) fn of(image: &'a InterleavedImage) -> Self {
        Self {
            pixels: bytemuck::cast_slice(image.bytes()),
            size: image.desc().size(),
        }
    }

    #[inline]
    fn tap<const N: usize>(self, x: i32, y: i32) -> Option<usize> {
        let pos = USizeVec2::new(usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        self.size.contains(pos).then(|| self.size.idx_of(pos) * N)
    }

    /// The `N` channels of the pixel at integer `(x, y)` in the low lanes of an `[f32; 4]`
    /// (unused lanes stay zero); out-of-bounds reads as all-zero. Only the low `N` lanes are
    /// written back, so the padding never affects output.
    #[inline]
    fn read<const N: usize>(self, x: i32, y: i32) -> [f32; 4] {
        let Some(base) = self.tap::<N>(x, y) else {
            return [0.0; 4];
        };
        let mut px = [0.0f32; 4];
        for (lane, &raw) in px.iter_mut().zip(&self.pixels[base..base + N]) {
            *lane = raw.to_f32();
        }
        px
    }

    /// The pixel whose area holds `point`, pixel `(x, y)` covering `[x, x + 1) × [y, y + 1)`, as
    /// [Vulkan](https://docs.vulkan.org/spec/latest/chapters/textures.html) selects a nearest
    /// texel. Rounding the centre-based position instead takes a point between two pixels to the
    /// even one, so a half-pixel shift doubles some and drops the others.
    #[inline]
    pub(super) fn nearest<const N: usize>(self, point: Vec2) -> [f32; 4] {
        self.read::<N>(point.x.floor() as i32, point.y.floor() as i32)
    }

    /// The mix of the four pixels whose centres surround `point`, a pixel's centre lying ½ past
    /// its corner; of four channels, the color in the shares the alphas give ([`share`]).
    #[inline]
    pub(super) fn bilinear<const N: usize>(self, point: Vec2) -> [f32; 4] {
        let pos = point - 0.5;
        let fx0 = pos.x.floor();
        let fy0 = pos.y.floor();
        let fx = pos.x - fx0;
        let fy = pos.y - fy0;
        let x0 = fx0 as i32;
        let y0 = fy0 as i32;
        // Saturating: past `i32::MAX` a tap lies outside the image either way.
        let (x1, y1) = (x0.saturating_add(1), y0.saturating_add(1));

        let c00 = self.read::<N>(x0, y0);
        let c10 = self.read::<N>(x1, y0);
        let c01 = self.read::<N>(x0, y1);
        let c11 = self.read::<N>(x1, y1);

        let mixed = |[top, bottom, down]: [f32; 3]| -> [f32; 4] {
            array::from_fn(|i| mix(mix(c00[i], c10[i], top), mix(c01[i], c11[i], bottom), down))
        };
        if N < 4 {
            return mixed([fx, fx, fy]);
        }
        let [a00, a10, a01, a11] = [c00[3], c10[3], c01[3], c11[3]];
        let (top, bottom) = (mix(a00, a10, fx), mix(a01, a11, fx));
        let alpha = mix(top, bottom, fy);
        let [red, green, blue, _] = mixed([
            share(a00, a10, fx, top),
            share(a01, a11, fx, bottom),
            share(top, bottom, fy, alpha),
        ]);
        [red, green, blue, alpha]
    }
}

/// `mix(a, b, t) = a * (1 - t) + b * t`, matching WGSL `mix`.
#[inline]
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// The share of the color beside `b` where the color beside `a` takes the rest, both weighed by
/// their alphas, which `t` mixes to `mixed`. Alphas that are equal keep `t` to the bit, so an
/// opaque image mixes as one of no alpha; a negative or NaN one weighs nothing, and neither does a
/// mix that has no alpha.
#[inline]
fn share(a: f32, b: f32, t: f32, mixed: f32) -> f32 {
    if a != b && a >= 0.0 && b >= 0.0 && mixed > 0.0 {
        b * t / mixed
    } else {
        t
    }
}
