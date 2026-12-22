//! The pixel scales registration judges residuals against, and where each number comes from.
//!
//! - [`max_sigma_from_fwhm`] sets `σ_max`, the noise scale the RANSAC scorer takes.
//! - [`recovery_radius`] turns `σ_max` into the distance the final fit's first pass accepts a
//!   nearest neighbour at, at the same 99% confidence the scorer's outlier boundary takes.

use crate::math::statistics;
use crate::math::statistics::CHI2_99_2DOF;
use crate::star_detection::star::Star;

/// The median FWHM of the unsaturated of `stars`, whose width is the seeing's; of every star where
/// all are saturated.
pub(super) fn median_fwhm<'a>(stars: impl IntoIterator<Item = &'a Star> + Clone) -> f64 {
    let mut fwhms: Vec<f32> = stars
        .clone()
        .into_iter()
        .filter(|star| !star.saturated)
        .map(|star| star.fwhm)
        .collect();
    if fwhms.is_empty() {
        fwhms.extend(stars.into_iter().map(|star| star.fwhm));
    }
    f64::from(statistics::median_mut(&mut fwhms))
}

/// `σ_max` (px) for RANSAC scoring, from the median FWHM of the two star catalogs.
///
/// Half the FWHM is not a centroid-noise estimate (real error is `≈ FWHM / (2.355·SNR)`, far
/// smaller) but an upper bound: the scorer treats residuals past `√χ²₀.₉₉(2)·σ_max ≈ 3.03·σ_max`
/// as outliers, putting the boundary at **≈ 1.5 FWHM**, past which a star is a different star. The
/// scorer's loss saturates at that scale: too tight discards real matches, too loose only costs
/// discrimination.
///
/// The 0.5 px floor covers undersampled frames, where half the FWHM would put the recovery radius
/// below the centroid quantization, and guarantees the `σ_max > 0` assert in
/// `RansacEstimator::new` that a catalog of zero-FWHM stars would trip.
pub(super) fn max_sigma_from_fwhm(median_fwhm: f64) -> f64 {
    (median_fwhm * 0.5).max(0.5)
}

/// Distance (px) within which match recovery accepts a target star as the partner of a predicted
/// reference position.
///
/// The same 1%-tail test the RANSAC scorer applies, in distance rather than squared distance:
/// `√χ²₀.₉₉(2)·σ_max`. Both share [`CHI2_99_2DOF`] so recovery cannot admit matches the scorer
/// would call outliers, or refuse ones it accepts.
pub(super) fn recovery_radius(max_sigma: f64) -> f64 {
    CHI2_99_2DOF.sqrt() * max_sigma
}

#[cfg(test)]
mod tests;
