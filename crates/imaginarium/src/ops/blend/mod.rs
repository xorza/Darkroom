mod cpu;
#[cfg(feature = "wgpu")]
mod gpu;
#[cfg(feature = "wgpu")]
mod pipeline;

use common::IntrospectEnum;

#[cfg(feature = "wgpu")]
use crate::gpu::Gpu;
#[cfg(feature = "wgpu")]
use crate::gpu::gpu_image::GpuImage;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::ops::clamp::Clamp;

/// Blend modes apply to color channels. Operand order matters for `Subtract` and `Overlay`. All
/// backends follow `BlendMode::blend`.
///
/// `type_id` is this enum's identity to an introspecting consumer, which stores it, so it is
/// fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, IntrospectEnum)]
#[config(type_id = "54d531cf-d353-4e30-8ea7-8823a9b5305f")]
#[repr(u8)]
pub enum BlendMode {
    /// `src` — the destination shows through only via the alpha mix.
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
    /// The mix of the blended value over `dst` on `[0, 1]`: 0 is `dst`, 1 the blended value.
    pub alpha: f32,
    /// The ends of the range each color channel's result is held to, after the alpha mix; an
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
    pub const fn mode(mut self, mode: BlendMode) -> Self {
        self.mode = mode;
        self
    }

    #[must_use]
    pub const fn alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }

    #[must_use]
    pub const fn clamp(mut self, clamp: Clamp) -> Self {
        self.clamp = clamp;
        self
    }

    /// Blends `src` (the top layer) over `dst` (the bottom one) in place on the CPU. An alpha
    /// channel is always mixed by `alpha` alone; the mode applies to the color channels.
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

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::ops::blend::BlendMode;

    impl BlendMode {
        /// Scalar reference on normalized channels. Mix as `blended * alpha + dst * (1 - alpha)`
        /// before applying [`Blend::clamp`](crate::ops::blend::Blend::clamp) and storage
        /// saturation.
        #[inline]
        pub(crate) fn blend(self, src: f32, dst: f32, alpha: f32) -> f32 {
            let blended = match self {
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
            };
            blended * alpha + dst * (1.0 - alpha)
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
