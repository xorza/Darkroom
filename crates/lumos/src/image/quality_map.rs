//! A stacked master's ancillary quality plane: one shared, or one per channel.

use common::Buffer2;
use imaginarium::{PlanarImage, PlaneMut};

use crate::image::linear_image::LinearImage;

/// A quality map that is either common to every image channel or channel-specific.
#[derive(Debug, Clone)]
pub enum QualityMap {
    Shared(Buffer2<f32>),
    PerChannel([Buffer2<f32>; 3]),
}

impl QualityMap {
    pub const fn channel(&self, channel: usize) -> &Buffer2<f32> {
        match self {
            Self::Shared(plane) => plane,
            Self::PerChannel(planes) => &planes[channel],
        }
    }

    pub(crate) fn channel_mut(&mut self, channel: usize) -> PlaneMut<'_> {
        PlaneMut::from(match self {
            Self::Shared(plane) => plane,
            Self::PerChannel(planes) => &mut planes[channel],
        })
    }
}

impl From<PlanarImage> for QualityMap {
    fn from(pixels: PlanarImage) -> Self {
        if pixels.is_mono() {
            Self::Shared(pixels.into_mono())
        } else {
            Self::PerChannel(pixels.into_rgb())
        }
    }
}

impl From<QualityMap> for LinearImage {
    fn from(map: QualityMap) -> Self {
        match map {
            QualityMap::Shared(plane) => Self::from(PlanarImage::new_mono(plane)),
            QualityMap::PerChannel(planes) => Self::from(PlanarImage::new_rgb(planes)),
        }
    }
}
