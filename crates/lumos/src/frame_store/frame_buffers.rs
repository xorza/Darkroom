//! [`FrameBuffers`]: a frame in RAM on its way to its tier, and [`NewFrame`], the plain one.

use common::Buffer2;

use crate::frame::frame_quality::FrameQuality;
use crate::image::frame::{Frame, Samples};

/// A frame's buffers in RAM as a tier stores them: moved in whole on the resident tier, written
/// and handed back on the spilled one, in the type they came in, for their producer to fill again.
pub(crate) trait FrameBuffers: Sized {
    type Samples: Samples;

    fn image(&self) -> &Frame<Self::Samples>;

    /// The quality the frame carries, its planes borrowed.
    fn quality(&self) -> FrameQuality<&Buffer2<f32>>;

    /// The pixels of its source one of the frame's covers, 1 for a frame nothing warped.
    fn pixel_area(&self) -> f64;

    /// The image and the quality planes, moved out.
    fn into_new(self) -> NewFrame<Frame<Self::Samples>>;
}

/// A frame made in RAM: its image and the quality it carries.
#[derive(Debug)]
pub(crate) struct NewFrame<I> {
    pub(crate) image: I,
    pub(crate) quality: FrameQuality<Buffer2<f32>>,
    /// [`FrameBuffers::pixel_area`].
    pub(crate) pixel_area: f64,
}

impl<S: Samples> FrameBuffers for NewFrame<Frame<S>> {
    type Samples = S;

    fn image(&self) -> &Frame<S> {
        &self.image
    }

    fn quality(&self) -> FrameQuality<&Buffer2<f32>> {
        self.quality.as_ref()
    }

    fn pixel_area(&self) -> f64 {
        self.pixel_area
    }

    fn into_new(self) -> Self {
        self
    }
}
