//! [`Anchor`]: the stars of an image outside a run, whose grid the run's master takes.

use common::USize2;

use crate::error::InvalidConfigField;
use crate::image::linear_image::LinearImage;
use crate::star_detection::star::Star;
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detector::StarDetector;

/// The stars and the size of an image no run stacks: masters of several filters, or of several
/// nights, aligned to one anchor lie on one pixel grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    stars: Vec<Star>,
    size: USize2,
}

impl Anchor {
    pub const fn new(stars: Vec<Star>, size: USize2) -> Self {
        Self { stars, size }
    }

    /// The stars `detection` finds in `image`, and its size.
    ///
    /// # Errors
    ///
    /// The first field of `detection` outside its range.
    pub fn of(
        image: &LinearImage,
        detection: &StarDetectionConfig,
    ) -> Result<Self, InvalidConfigField> {
        detection.validate()?;
        let detected = StarDetector::new(detection.clone()).detect(image);
        Ok(Self::new(detected.stars, image.desc().size()))
    }

    pub fn stars(&self) -> &[Star] {
        &self.stars
    }

    pub const fn size(&self) -> USize2 {
        self.size
    }
}
