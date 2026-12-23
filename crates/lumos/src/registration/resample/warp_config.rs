//! [`WarpConfig`]: how a warp resamples a frame, and the kernel it resamples with.

use crate::image::linear_image::LinearImage;
use crate::registration::resample::source_image::SourceImage;
use crate::registration::resample::{Warp, WarpResult, WarpScratch};
use crate::registration::warp_transform::WarpTransform;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InterpolationMethod {
    Nearest,
    Bilinear,
    Bicubic,
    Lanczos2,
    /// Lanczos-3 (6×6 taps), the default
    #[default]
    Lanczos3,
    /// Lanczos-4 (8×8 taps): a sharper frequency cutoff than Lanczos-3, at more ringing and cost
    Lanczos4,
}

impl InterpolationMethod {
    pub const ALL: [Self; 6] = [
        Self::Nearest,
        Self::Bilinear,
        Self::Bicubic,
        Self::Lanczos2,
        Self::Lanczos3,
        Self::Lanczos4,
    ];
}

/// What a warp does where a kernel with negative lobes (Bicubic and the Lanczos family) reads a
/// sample under every pixel around it, as beside a bright star.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Ringing {
    /// Hold the sample to the least valid pixel of the 4 × 4 around it, a square a shrinking warp
    /// widens by its scale. Every other sample is the plain kernel's.
    #[default]
    Floored,
    /// Keep the plain kernel's undershoot, so the warp is linear in the source.
    Kept,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WarpConfig {
    /// Resampling kernel. A position outside the closed source pixel footprint reads 0 with
    /// coverage and confidence 0 and flags `NO_DATA`; one inside it with partial kernel support is
    /// reconstructed from real source pixels only.
    pub method: InterpolationMethod,
    pub ringing: Ringing,
}

impl WarpConfig {
    /// `image` warped by `transform` onto the reference frame's grid.
    ///
    /// An interpolating warp samples the source's surface brightness at each output pixel and
    /// multiplies by no Jacobian, so a frame registered at another plate scale keeps its sky level
    /// per pixel, as every stacker's registration does. Use `result.warp()` for the transform of a
    /// `RegistrationResult`, or `WarpTransform::from(transform)` for a plain one.
    ///
    /// The output has the dimensions and metadata of `image`, and the quality maps of
    /// [`WarpResult`] are always produced.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use lumos::{LinearImage, Registrar, RegistrationConfig, Star, WarpConfig};
    ///
    /// # fn example(ref_stars: &[Star], target_stars: &[Star], target_image: &LinearImage)
    /// # -> Result<(), Box<dyn std::error::Error>> {
    /// let result = Registrar::new(RegistrationConfig::default()).register(ref_stars, target_stars)?;
    /// let aligned = WarpConfig::default().warp(target_image, result.warp()).image;
    /// # Ok(())
    /// # }
    /// ```
    pub fn warp(self, image: &LinearImage, transform: &WarpTransform) -> WarpResult {
        let mut result = WarpResult::new(image.desc());
        let warp = Warp {
            transform,
            params: self,
        };
        result.warp_into(&SourceImage::of(image), warp, &WarpScratch::default());
        result
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use common::Buffer2;
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::image::linear_image::LinearImage;
    use crate::registration::resample::warp_config::{InterpolationMethod, WarpConfig};
    use crate::registration::warp_transform::WarpTransform;

    impl WarpConfig {
        /// One plane warped on its own by `transform`, as the kernel tests and plane benches use.
        pub(crate) fn warp_plane(
            self,
            input: &Buffer2<f32>,
            transform: &WarpTransform,
        ) -> Buffer2<f32> {
            let image = LinearImage::from_interleaved(
                PlanarDesc::new(input.size(), ChannelLayout::Mono),
                input.pixels().to_vec(),
            );
            let warped = self.warp(&image, transform);
            Buffer2::new(input.size(), warped.image.channel(0).pixels().to_vec())
        }

        pub(crate) fn with_method(method: InterpolationMethod) -> Self {
            Self {
                method,
                ..Self::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::registration::resample::warp_config::{InterpolationMethod, Ringing, WarpConfig};

    #[test]
    fn warp_params_defaults() {
        let default = WarpConfig::default();
        assert_eq!(default.method, InterpolationMethod::Lanczos3);
        assert_eq!(default.ringing, Ringing::Floored);
    }
}
