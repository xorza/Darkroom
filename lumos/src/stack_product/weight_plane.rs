//! [`WeightPlane`]: a stack product's weight plane and what its frame weights were.

use crate::image::quality_map::QualityMap;
use crate::io::fits::lumos_extension::WeightUnits;

/// The WHT map, `Σwᵢ` over whatever formed each pixel, beside what the frame weights it sums were;
/// a plane means nothing without its kind, so they are written together.
#[derive(Debug)]
pub struct WeightPlane {
    /// One plane every channel shares, or one per channel.
    pub map: QualityMap,
    pub kind: WeightKind,
}

/// What the frame weights a [`WeightPlane`] sums were: what the plane means, and its units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightKind {
    /// Unit weights: the plane counts the frames that formed a pixel (a drizzled frame by the
    /// share of its drops) and carries no units.
    Count,
    /// Each frame's inverse noise variance: the plane is the inverse variance of each mean pixel,
    /// in the image's units to the power −2 (see
    /// [`StackProduct::weight`](crate::StackProduct::weight) for a median pixel).
    InverseVariance,
    /// Each frame's inverse noise variance over its FWHM relative to the reference's, in the same
    /// units: what each mean pixel was divided by, and not its inverse variance.
    PointSource,
}

impl WeightKind {
    /// The units the weight plane is in, which set its FITS scaling.
    pub(crate) const fn units(self) -> WeightUnits {
        match self {
            Self::Count => WeightUnits::Unitless,
            Self::InverseVariance | Self::PointSource => WeightUnits::InverseSquare,
        }
    }
}
