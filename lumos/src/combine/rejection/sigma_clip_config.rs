//! Iterative kappa-sigma clipping: reject beyond `k` sigma of the median, repeat.

use crate::combine::rejection::pass::{Narrowing, Pass};
use crate::combine::rejection::rejection_scale::RejectionScale;
use crate::combine::rejection::scratch_buffers::MethodScratch;
use crate::combine::rejection::sigma_bounds::SigmaBounds;
use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;

/// Configuration for sigma clipping.
///
/// Each pass keeps the samples within `sigma` of the median, in the unit `scale` names.
/// Asymmetric bounds reject one side harder, for example bright satellite trails and cosmic rays.
///
/// A later pass measures the robust scale with the rejected samples in their places, so the tails
/// earlier passes cut do not shrink σ. Measuring the survivors' MAD as a complete sample instead
/// rejects 5.5% of ten clean samples at 2.5σ over three passes; this rejects 3.7%, against the
/// Gaussian tail share of 1.24%. Siril clips about the median by the survivors' standard deviation
/// and repeats until a pass rejects nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SigmaClipConfig {
    /// How far either side of the median a value may sit, in sigma.
    pub sigma: SigmaBounds,
    /// The most passes to run; the clip stops earlier when a pass rejects nothing.
    pub max_iterations: u32,
    pub scale: RejectionScale,
    /// How much of what a pixel's neighbours show differently a sample may lie past its band,
    /// from 0. Frames of different seeing or subpixel placement differ on a star's flank by a share
    /// of its slope, which no noise model knows, and a band of noise alone cuts the star's own
    /// light. The tolerance is this share of the range of the medians of the 3 × 3 pixels around,
    /// less what noise alone gives that range, so a flat sky has none and a hit there is cut as
    /// before. A mosaic has none anywhere, as its neighbours are of other colors.
    pub structure: f32,
}

impl Default for SigmaClipConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl SigmaClipConfig {
    /// 3σ either side, for at most 3 passes, in the robust unit, with the whole structure.
    pub const DEFAULT: Self = Self {
        sigma: SigmaBounds::symmetric(3.0),
        max_iterations: 3,
        scale: RejectionScale::Robust,
        structure: 1.0,
    };

    /// Validate the thresholds, that the cap leaves at least one pass, and the structure's share.
    pub(crate) fn validate(self) -> Result<(), InvalidConfigField> {
        self.sigma.validate()?;
        ConfigField::new("max_iterations", self.max_iterations)
            .must_be("at least 1", self.max_iterations >= 1)?;
        ConfigField::new("structure", self.structure)
            .finite_and("finite and at least 0", |structure| structure >= 0.0)
    }

    pub(crate) fn narrow(self, pass: &Pass<'_>, scratch: &mut MethodScratch) -> Narrowing {
        Narrowing::PerSample(pass.clip_about_median(self.sigma, self.scale, scratch))
    }
}
