mod cpu;
#[cfg(feature = "wgpu")]
mod gpu;

use common::LibmVec2;
use glam::{Affine2, Mat2, Vec2};

#[cfg(feature = "wgpu")]
use crate::gpu::Gpu;
#[cfg(feature = "wgpu")]
use crate::gpu::gpu_image::GpuImage;
use crate::interleaved::interleaved_image::InterleavedImage;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FilterMode {
    /// Nearest neighbor sampling - fast but can produce aliasing.
    Nearest,
    /// Bilinear interpolation - smoother results.
    #[default]
    Bilinear,
}

/// A resample of an image through an affine transform. Each step applies after those before it.
#[derive(Debug, Clone, Copy)]
pub struct AffineWarp {
    /// The transform from input pixels to output pixels.
    pub transform: Affine2,
    pub filter: FilterMode,
}

impl Default for AffineWarp {
    fn default() -> Self {
        Self {
            transform: Affine2::IDENTITY,
            filter: FilterMode::default(),
        }
    }
}

/// The rotation by `angle` radians, as `Affine2::from_angle` builds it but from `Libm`'s sine and
/// cosine.
fn turn(angle: f32) -> Affine2 {
    let rotor = Vec2::libm_from_angle(angle);
    Affine2::from_mat2(Mat2::from_cols(rotor, rotor.perp()))
}

impl AffineWarp {
    pub fn new() -> Self {
        Self::default()
    }

    fn then(mut self, step: Affine2) -> Self {
        self.transform = step * self.transform;
        self
    }

    fn then_around(self, step: Affine2, center: Vec2) -> Self {
        self.translate(-center).then(step).translate(center)
    }

    /// Applies a scale about the origin, the image's top-left corner.
    #[must_use]
    pub fn scale(self, scale: Vec2) -> Self {
        self.then(Affine2::from_scale(scale))
    }

    /// Applies a scale about `center`.
    #[must_use]
    pub fn scale_around(self, scale: Vec2, center: Vec2) -> Self {
        self.then_around(Affine2::from_scale(scale), center)
    }

    /// Applies a rotation by `angle` radians about the origin, the image's top-left corner.
    #[must_use]
    pub fn rotate(self, angle: f32) -> Self {
        self.then(turn(angle))
    }

    /// Applies a rotation by `angle` radians about `center`.
    #[must_use]
    pub fn rotate_around(self, angle: f32, center: Vec2) -> Self {
        self.then_around(turn(angle), center)
    }

    #[must_use]
    pub fn translate(self, shift: Vec2) -> Self {
        self.then(Affine2::from_translation(shift))
    }

    #[must_use]
    pub const fn filter(mut self, filter: FilterMode) -> Self {
        self.filter = filter;
        self
    }

    /// Requires finite coefficients, a normal determinant and a finite inverse. Check untrusted
    /// transforms before applying them.
    pub fn is_invertible(&self) -> bool {
        self.transform.is_finite()
            && self.transform.matrix2.determinant().is_normal()
            && self.transform.inverse().is_finite()
    }

    /// The output-to-input map every backend samples through.
    ///
    /// # Panics
    /// Unless [`Self::is_invertible`].
    pub(crate) fn inverse(&self) -> Affine2 {
        assert!(
            self.is_invertible(),
            "the transform is not invertible: {:?}",
            self.transform
        );
        self.transform.inverse()
    }

    /// Applies the affine transform on the CPU, sampling `input` into `output`.
    ///
    /// `output`'s descriptor sets the size of the result (which may differ from
    /// the input's); output pixels whose source maps outside the input are zero.
    /// Bilinear mixes the color of the pixels by their alphas, so what a clear one hides does not
    /// show.
    ///
    /// # Panics
    /// Panics if input and output have different color formats, or if the
    /// transform is not invertible.
    pub fn apply_cpu(&self, input: &InterleavedImage, output: &mut InterleavedImage) {
        cpu::apply(self, input, output);
    }

    /// Applies the transform on the GPU, sampling `input` into `output`, as
    /// [`Self::apply_cpu`] does.
    ///
    /// # Panics
    /// Panics if input and output have different color formats, or if the
    /// transform is not invertible.
    #[cfg(feature = "wgpu")]
    pub fn apply_gpu(&self, gpu: &Gpu, input: &GpuImage, output: &mut GpuImage) {
        gpu::apply(self, gpu, input, output);
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
