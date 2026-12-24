//! [`DefectSummary`]: how many pixels a defect map names, in all and per color.

use std::fmt;
use std::fmt::{Display, Formatter};

use crate::image::cfa::per_color::PerColor;

/// Read-only defect statistics of a calibration bundle: the hot and cold pixels in all, and per
/// color of the sensor's filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefectSummary {
    pub hot_pixels: usize,
    pub cold_pixels: usize,
    /// Pixels in either class, a pixel in both once.
    pub defective_pixels: usize,
    pub pixels: usize,
    pub colors: PerColor<ColorDefects>,
}

impl DefectSummary {
    pub fn percentage(&self) -> f32 {
        percentage(self.defective_pixels, self.pixels)
    }
}

/// The defects of one color of the sensor's filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColorDefects {
    pub hot: usize,
    pub cold: usize,
    pub defective: usize,
    pub photosites: usize,
    /// Whether the hot pixels reached the cap of 1% of the color's photosites: the detection found
    /// at least that many above its cut, and kept the brightest.
    pub at_hot_cap: bool,
}

impl ColorDefects {
    /// The defective photosites as a percentage of this color's; `0` for a color the sensor lacks.
    pub fn percentage(&self) -> f32 {
        percentage(self.defective, self.photosites)
    }
}

fn percentage(part: usize, whole: usize) -> f32 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f32 / whole as f32
    }
}

/// `12 defective pixels, 0.005%`, and on a color sensor each color's share after it:
/// `(R 0.010%, G 0.002%, B 0.008%)`.
impl Display for DefectSummary {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let noun = if self.defective_pixels == 1 {
            "pixel"
        } else {
            "pixels"
        };
        write!(
            formatter,
            "{} defective {noun}, {:.3}%",
            self.defective_pixels,
            self.percentage()
        )?;
        if let PerColor::Mosaic([red, green, blue]) = &self.colors {
            write!(
                formatter,
                " (R {:.3}%, G {:.3}%, B {:.3}%)",
                red.percentage(),
                green.percentage(),
                blue.percentage()
            )?;
        }
        Ok(())
    }
}
