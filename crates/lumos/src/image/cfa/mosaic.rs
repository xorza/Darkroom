//! [`Mosaic`]: a color filter pattern over a sensor's photosites.

use imaginarium::ChannelLayout;
use serde::{Deserialize, Serialize};

use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_color::CfaColor;
use crate::image::cfa::xtrans_pattern::XTransPattern;
use crate::image::metadata::image_provenance::ColorProvenance;
use glam::USizeVec2;

/// A pattern of red, green and blue filters over a sensor's photosites, anchored at the origin of
/// the image data it accompanies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mosaic {
    Bayer(BayerPattern),
    XTrans(XTransPattern),
}

impl Mosaic {
    #[inline(always)]
    pub const fn color_at(&self, pos: USizeVec2) -> CfaColor {
        match self {
            Self::Bayer(pattern) => pattern.color_at(pos),
            Self::XTrans(pattern) => pattern.color_at(pos),
        }
    }

    /// The color slot of the photosite at `pos`: its [`CfaColor::idx`].
    #[inline(always)]
    pub const fn slot_at(&self, pos: USizeVec2) -> usize {
        self.color_at(pos).idx()
    }

    /// The pattern's period on each axis: `color_at` repeats every `period` pixels.
    pub(crate) const fn period(&self) -> usize {
        match self {
            Self::Bayer(_) => 2,
            Self::XTrans(_) => 6,
        }
    }

    /// The share of the photosites each color holds: a quarter, a half and a quarter of a Bayer
    /// pattern, 8, 20 and 8 of an X-Trans pattern's 36.
    pub(crate) fn photosite_shares(&self) -> [f32; 3] {
        let period = self.period();
        let mut counts = [0u8; 3];
        for y in 0..period {
            for x in 0..period {
                counts[self.slot_at(USizeVec2::new(x, y))] += 1;
            }
        }
        counts.map(|count| f32::from(count) / (period * period) as f32)
    }

    /// The planes the pattern's colors make: red, green and blue.
    pub const fn color_layout(&self) -> ChannelLayout {
        ChannelLayout::Rgb
    }

    pub const fn color_count(&self) -> usize {
        self.color_layout().count()
    }

    /// What the color of the planes the pattern's colors make means: the sensor's own RGB.
    pub(crate) const fn planes_color(self) -> ColorProvenance {
        ColorProvenance::SensorRgb
    }
}
