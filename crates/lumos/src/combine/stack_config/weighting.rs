//! [`Weighting`]: how each frame weighs in the mean.

use common::IntrospectEnum;

/// Frame weighting strategy.
///
/// No manual weights: a weight is per-frame data, which a configuration shared by every frame of
/// a role does not hold. IRAF `imcombine`, ccdproc and PixInsight state one per frame where they
/// take one.
///
/// `type_id` is this enum's identity to an introspecting consumer; that consumer stores it, so it
/// is fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "a1f9be81-a6f8-44a6-b9c4-7a558e98d1df")]
pub enum Weighting {
    /// Each frame's inverse noise variance per channel, `w = 1/(gain·σ)²`: σ is the white noise
    /// measured on the frame (by the multiresolution estimator, or per color on a mosaic) and
    /// `gain` its normalization. Not normalized, so the weight plane is an inverse variance. A
    /// frame with no measured noise is an error.
    Noise,
    /// The noise weight over the frame's FWHM, `w = FWHM_ref/((gain·σ)²·FWHM)`, for a stack whose
    /// stars matter more than its nebulae: of half its frames at FWHM 2.5 and half at 5 a point
    /// source keeps 0.97 of the best SNR where noise weights keep 0.91, and an extended one 0.95.
    /// Not Siril's `1/FWHM²`, which no set gains by and an extended source loses 6% to. Only a
    /// registered run measures its frames' stars; a frame of no known FWHM is an error.
    PointSource,
    Equal,
}
