//! [`Combine`]: how the samples at one pixel become one value, and its presets.

use crate::combine::rejection::Rejection;
use crate::combine::rejection::sigma_clip_config::SigmaClipConfig;
use crate::combine::stack_config::small_n::SmallN;
use crate::combine::stack_config::trail_growth::TrailGrowth;
use crate::stack_product::quality_planes::QualityPlanes;

/// How the samples at one pixel become one value.
///
/// A small-sample fallback exists only beside a rejection, whose statistics it stands in for, and
/// never rejects itself: both by the variants. Refused: a mean with `Rejection::None`, and a
/// fallback typed as a combine method, which admits a rejecting one. The constructors are the
/// presets; normalization and weighting belong to the frames' role, which
/// [`StackConfig`](crate::StackConfig)'s presets carry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Combine {
    /// The median of the samples: implicit outlier rejection, unweighted.
    Median,
    /// The weighted mean of every sample.
    Mean,
    /// The weighted mean of the samples `rejection` keeps, or `small_n`'s fallback at a pixel
    /// fewer frames reached. With `trails`, a frame is left out around the trails cut from it too.
    RejectedMean {
        rejection: Rejection,
        small_n: Option<SmallN>,
        trails: Option<TrailGrowth>,
    },
}

impl Combine {
    /// The weighted mean of what `rejection` keeps, falling back as [`Rejection::small_n`] says.
    pub const fn rejected(rejection: Rejection) -> Self {
        Self::RejectedMean {
            rejection,
            small_n: rejection.small_n(),
            trails: None,
        }
    }

    /// Sigma-clipped mean, with the median below the frames sigma statistics need.
    pub const fn sigma_clip(sigma: f32) -> Self {
        Self::rejected(Rejection::sigma_clip(sigma))
    }

    /// Winsorized sigma clipping, with the median below four samples: it clips once, about a Huber
    /// estimate of every sample. On ten clean samples at k = 3 it rejects 0.12% under the frames' noise floor
    /// and 1.5% with none, against the Gaussian tail share of 0.27%.
    pub const fn winsorized(sigma: f32) -> Self {
        Self::rejected(Rejection::winsorized(sigma))
    }

    /// A trimmed mean, dropping `percent` of the samples from each end, with the median below five
    /// samples.
    pub const fn trim(percent: f32) -> Self {
        Self::rejected(Rejection::trim(percent))
    }

    /// Validation-constrained automatic GESD with a median fallback below its supported sample
    /// size.
    pub const fn gesd() -> Self {
        Self::rejected(Rejection::gesd())
    }

    /// Whether an outlier among a pixel's samples stays out of its value.
    pub(crate) const fn clips(self) -> bool {
        !matches!(self, Self::Mean)
    }

    /// Whether a sigma clip's band widens by what a pixel's neighbours show differently.
    pub(crate) fn reads_structure(self) -> bool {
        matches!(
            self,
            Self::RejectedMean {
                rejection: Rejection::SigmaClip(SigmaClipConfig { structure, .. }),
                ..
            } if structure > 0.0
        )
    }

    /// How a trail cut from a frame grows, when it does.
    pub(crate) const fn trails(self) -> Option<TrailGrowth> {
        match self {
            Self::RejectedMean { trails, .. } => trails,
            Self::Median | Self::Mean => None,
        }
    }

    /// The planes of `requested` this combine can produce: inverse variance and dispersion belong
    /// to a weighted mean, and a median is not a linear combination.
    pub(crate) const fn planes(self, requested: QualityPlanes) -> QualityPlanes {
        let weighted_mean = !matches!(self, Self::Median);
        QualityPlanes {
            inverse_variance: requested.inverse_variance && weighted_mean,
            dispersion: requested.dispersion && weighted_mean,
            ..requested
        }
    }
}
