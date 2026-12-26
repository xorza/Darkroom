//! [`TriangleConfig`]: how triangle matching pairs the stars of two frames.

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;

/// A triangle matches only one of its own orientation, never its mirror image, as Astroalign
/// matches: the estimators fit no reflection and RANSAC refuses a mirrored hypothesis, so a
/// mirrored match could only vote for wrong pairs. A frame set of mixed row order, the usual
/// source of a mirror, is refused at admission.
#[derive(Debug, Clone, PartialEq)]
pub struct TriangleConfig {
    /// How far two triangles' side ratios may differ and still match, whose chance matches
    /// grow with its square. Default: 0.005, about 1 px over the 200 px between the brightest stars.
    pub ratio_tolerance: f64,
    /// The votes a star pair needs to be a match. Default: 3.
    pub min_votes: usize,
}

impl TriangleConfig {
    pub(crate) fn validate(&self) -> Result<(), InvalidConfigField> {
        ConfigField::new("ratio_tolerance", self.ratio_tolerance)
            .finite_and("finite and in (0, 1)", |value| value > 0.0 && value < 1.0)?;
        ConfigField::count("min_votes", self.min_votes).must_be("at least 1", self.min_votes >= 1)
    }
}

impl Default for TriangleConfig {
    fn default() -> Self {
        Self {
            ratio_tolerance: 0.005,
            min_votes: 3,
        }
    }
}
