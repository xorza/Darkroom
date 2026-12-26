//! [`StackFrame`]: one input frame for [`StackConfig::stack_images`], with the frame quality a
//! registered frame carries.
//!
//! [`StackConfig::stack_images`]: crate::combine::stack_config::StackConfig::stack_images

use common::Buffer2;

use crate::frame::admitted::Admitted;
use crate::frame::frame_quality::FrameQuality;
use crate::image::linear_image::LinearImage;
use crate::registration::resample::WarpResult;

/// One input frame for
/// [`StackConfig::stack_images`](crate::combine::stack_config::StackConfig::stack_images), with
/// the per-pixel frame quality a registered frame carries.
///
/// Coverage gates whether a warped sample has meaningful source support; confidence is an
/// independent inverse-variance multiplier. A frame with neither has full support at unit
/// confidence. Plain `LinearImage`s convert with `.into()`; registered frames use
/// [`StackFrame::registered`] so source-domain noise is captured before interpolation.
#[derive(Debug, Clone)]
pub struct StackFrame {
    pub(crate) image: LinearImage,
    pub(crate) quality: FrameQuality<Buffer2<f32>>,
    pub(crate) admitted: Admitted,
    /// The pixels of its source one of its own covers.
    pub(crate) pixel_area: f64,
}

impl StackFrame {
    /// Build a registered stack frame while preserving statistics from before interpolation.
    pub fn registered(source: &LinearImage, warped: WarpResult) -> Self {
        Self {
            admitted: Admitted::measure(source),
            image: warped.image,
            pixel_area: warped.pixel_area,
            quality: FrameQuality::Planes {
                coverage: warped.coverage,
                confidence: warped.confidence,
            },
        }
    }
}

impl From<LinearImage> for StackFrame {
    fn from(image: LinearImage) -> Self {
        let admitted = Admitted::measure(&image);
        let quality = FrameQuality::for_unwarped(image.flag_counts());
        Self {
            image,
            quality,
            admitted,
            pixel_area: 1.0,
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use common::Buffer2;

    use crate::combine::stack_frame::StackFrame;
    use crate::frame::frame_quality::FrameQuality;
    use crate::image::linear_image::LinearImage;
    use crate::image::metadata::bg_split::BgSplit;

    /// `frame` measured to have white noise `sigma` in every slot, so each of its samples has
    /// variance `sigma²` over its confidence.
    pub(crate) fn with_noise(mut frame: StackFrame, sigma: f32) -> StackFrame {
        for bg in &mut frame.admitted.stats.bg {
            *bg = BgSplit::of_sigma(sigma);
        }
        frame
    }

    pub(crate) fn stack_frame(
        image: LinearImage,
        quality: FrameQuality<Buffer2<f32>>,
    ) -> StackFrame {
        let mut frame = StackFrame::from(image);
        frame.quality = quality;
        frame
    }
}
