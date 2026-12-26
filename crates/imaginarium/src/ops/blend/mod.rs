mod cpu;
#[cfg(feature = "wgpu")]
mod gpu;

use common::IntrospectEnum;

#[cfg(feature = "wgpu")]
use crate::gpu::Gpu;
#[cfg(feature = "wgpu")]
use crate::gpu::gpu_image::GpuImage;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::ops::clamp::Clamp;

/// What a blend makes of a source's color and the destination's. Operand order matters for
/// `Subtract` and `Overlay`.
///
/// `type_id` is this enum's identity to an introspecting consumer, which stores it, so it is
/// fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, IntrospectEnum)]
#[config(type_id = "54d531cf-d353-4e30-8ea7-8823a9b5305f")]
#[repr(u8)]
pub enum BlendMode {
    /// `src` — the destination shows through only by the alphas.
    #[default]
    Normal,
    /// `src + dst`.
    Add,
    /// `dst - src`.
    Subtract,
    /// `src * dst`.
    Multiply,
    /// `1 - (1 - src) * (1 - dst)` — Multiply on the inverted operands.
    Screen,
    /// Multiply where `dst < 0.5`, Screen above it.
    Overlay,
}

/// Parameters for image blending.
#[derive(Debug, Clone, Copy)]
pub struct Blend {
    pub mode: BlendMode,
    /// The opacity of the source on `[0, 1]`, times its own alpha where it has one: 0 is `dst`.
    pub alpha: f32,
    /// The ends of the range each color channel's result is held to, after the mix; an
    /// integer one saturates to its range whatever this is, and an alpha channel is not held.
    pub clamp: Clamp,
}

impl Default for Blend {
    fn default() -> Self {
        Self::new(BlendMode::Normal, 1.0)
    }
}

impl Blend {
    /// `mode` at `alpha` under [`Clamp::DEFAULT`].
    pub const fn new(mode: BlendMode, alpha: f32) -> Self {
        Self {
            mode,
            alpha,
            clamp: Clamp::DEFAULT,
        }
    }

    #[must_use]
    pub const fn clamp(mut self, clamp: Clamp) -> Self {
        self.clamp = clamp;
        self
    }

    /// Lays `src` (the top layer) over `dst` (the bottom one) in place on the CPU. A clear part of
    /// an RGBA `src` leaves `dst` as it is, a clear part of `dst` takes the color of `src` as it
    /// is, and the result covers what either does.
    ///
    /// # Panics
    /// Panics unless both images share a descriptor.
    pub fn apply_cpu(self, src: &InterleavedImage, dst: &mut InterleavedImage) {
        cpu::apply(self, src, dst);
    }

    /// Blends `src` over `dst` in place on the GPU, as [`Self::apply_cpu`] does.
    ///
    /// # Panics
    /// Panics unless both images share a descriptor.
    #[cfg(feature = "wgpu")]
    pub fn apply_gpu(self, gpu: &Gpu, src: &GpuImage, dst: &mut GpuImage) {
        gpu::apply(self, gpu, src, dst);
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;

/// The scalar reference on normalized values, which the kernels and the shader follow.
#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::array;

    use crate::ops::blend::{Blend, BlendMode};
    use crate::ops::clamp::internals::hold;

    impl BlendMode {
        #[inline]
        fn formula(self, src: f32, dst: f32) -> f32 {
            match self {
                Self::Normal => src,
                Self::Add => src + dst,
                Self::Subtract => dst - src,
                Self::Multiply => src * dst,
                Self::Screen => 1.0 - (1.0 - src) * (1.0 - dst),
                Self::Overlay => {
                    if dst < 0.5 {
                        2.0 * src * dst
                    } else {
                        1.0 - 2.0 * (1.0 - src) * (1.0 - dst)
                    }
                }
            }
        }
    }

    impl Blend {
        /// One channel of a pixel that has no alpha.
        #[inline]
        pub(crate) fn color(self, src: f32, dst: f32) -> f32 {
            self.mixed(self.mode.formula(src, dst), dst, self.alpha)
        }

        /// An RGBA pixel over another, as the W3C's
        /// [compositing](https://www.w3.org/TR/compositing-1/#generalformula) lays a source over a
        /// backdrop. Over an opaque one the alphas are not divided, so a color keeps the bits
        /// [`Self::color`] gives it.
        #[inline]
        pub(crate) fn over(self, src: [f32; 4], dst: [f32; 4]) -> [f32; 4] {
            let [src_alpha, dst_alpha] = [src[3] * self.alpha, dst[3]];
            let opaque = dst_alpha == 1.0;
            let union = src_alpha + dst_alpha * (1.0 - src_alpha);
            let share = if opaque {
                src_alpha
            } else if union > 0.0 {
                src_alpha / union
            } else {
                0.0
            };
            array::from_fn(|channel| {
                if channel == 3 {
                    return if opaque { 1.0 } else { union };
                }
                let (src, dst) = (src[channel], dst[channel]);
                let blended = self.mode.formula(src, dst);
                let blended = if opaque || self.mode == BlendMode::Normal {
                    blended
                } else {
                    (1.0 - dst_alpha) * src + dst_alpha * blended
                };
                self.mixed(blended, dst, share)
            })
        }

        /// `share` of `blended` over `dst`, held to the clamp's ends of `[0, 1]`.
        #[inline]
        fn mixed(self, blended: f32, dst: f32, share: f32) -> f32 {
            let mixed = blended * share + dst * (1.0 - share);
            hold(mixed, self.clamp.low(), self.clamp.high(1.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use common::IntrospectEnum;

    use crate::ops::blend::BlendMode;

    /// The names are what a saved graph holds, so a renamed variant is a format change.
    #[test]
    fn each_mode_keeps_its_stored_name_and_label() {
        assert_eq!(
            BlendMode::VARIANTS,
            ["normal", "add", "subtract", "multiply", "screen", "overlay"]
        );
        assert_eq!(
            BlendMode::LABELS,
            ["Normal", "Add", "Subtract", "Multiply", "Screen", "Overlay"]
        );
        assert_eq!(BlendMode::DISPLAY_NAME, "Blend Mode");
    }
}
