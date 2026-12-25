//! [`ThresholdParams`]: the level a residual pixel must clear to be detected.

use common::Buffer2;
use rayon::prelude::*;

use crate::bg_mesh::mesh_surface::MeshSurface;
use crate::bit_buffer2::BitBuffer2;
use crate::star_detection::threshold_mask::simd::ProcessWords;
use simd::Kernel;

/// How many σ above the noise a pixel must sit, and the floor its σ is held to first: a residual
/// is detected where it exceeds `sigma · max(noise, min_noise)`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ThresholdParams {
    pub(crate) sigma: f32,
    /// Floor applied to each per-pixel σ, in the samples' own units; the pipeline passes
    /// [`SkyNoise::floor`](crate::star_detection::bg::sky_noise::SkyNoise::floor).
    pub(crate) min_noise: f32,
}

impl ThresholdParams {
    /// The level a residual must exceed where the noise is `noise`, as the kernel computes it.
    pub(crate) const fn level(self, noise: f32) -> f32 {
        self.sigma * noise.max(self.min_noise)
    }

    /// Fill `mask` from a residual, an image whose sky is already subtracted (matched-filtered or
    /// not): bit `i` set where `residual[i] > sigma · max(noise[i], min_noise)`. `residual` and
    /// `noise` have the mask's dimensions; the mask's row padding is left clear.
    pub(crate) fn fill_mask(
        self,
        residual: &Buffer2<f32>,
        noise: &MeshSurface,
        mask: &mut BitBuffer2,
    ) {
        let width = mask.size().width;
        debug_assert_eq!(width, residual.width());
        debug_assert_eq!(mask.size().height, residual.height());
        mask.par_rows_mut().enumerate().for_each(|(y, row_words)| {
            let mut noise = noise.reader();
            ProcessWords {
                pixels: residual.row(y),
                noise: noise.row(y),
                threshold: self,
                words: row_words,
            }
            .dispatch();
        });
    }
}

#[cfg(test)]
mod test_internals {
    use crate::star_detection::threshold_mask::threshold_params::ThresholdParams;

    /// The σ floor this module's tests threshold with, shared with the kernel cross-checks in
    /// `threshold_mask::simd`. Fixed so every case is graded on the noise it declares, and low
    /// enough never to bind on it.
    const TEST_MIN_NOISE: f32 = 1e-6;

    impl ThresholdParams {
        pub(crate) const fn test(sigma: f32) -> Self {
            Self {
                sigma,
                min_noise: TEST_MIN_NOISE,
            }
        }
    }
}
