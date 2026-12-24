//! [`MeasureGrid`]: what follows from the FWHM a detection expects, shared by every star of it.

use crate::math::fwhm;
use crate::star_detection::centroid::stamp::StampGrid;
use crate::star_detection::convolution::MAX_FWHM;
use common::Libm;

/// The flux aperture's radius, and the stamp's, as a multiple of FWHM. A circle of 1.75 FWHM =
/// 4.12σ holds `1 − exp(−4.12²/2)` = 99.98% of a Gaussian's flux, and 91% of a β = 2.5 Moffat's.
pub(super) const APERTURE_FWHM: f32 = 1.75;

pub(super) const MIN_STAMP_RADIUS: usize = 4;

/// The stamp of the widest star a filter is made for.
#[expect(clippy::cast_sign_loss, reason = "a product of two positive constants")]
pub(super) const MAX_STAMP_RADIUS: usize = (APERTURE_FWHM * MAX_FWHM).ceil() as usize;

/// The share of a Moffat profile's flux the sky annulus keeps inside its inner radius.
const ANNULUS_ENCLOSED_FLUX: f64 = 0.99;

/// The Moffat β the annulus is placed for: atmospheric seeing's wings, the heaviest assumed.
const ANNULUS_MOFFAT_BETA: f64 = 2.5;

#[expect(
    clippy::cast_sign_loss,
    reason = "a non-positive FWHM saturates to 0 and takes the minimum radius"
)]
pub(super) const fn stamp_radius(expected_fwhm: f32) -> usize {
    let radius = (expected_fwhm * APERTURE_FWHM).ceil() as usize;
    if radius < MIN_STAMP_RADIUS {
        MIN_STAMP_RADIUS
    } else if radius > MAX_STAMP_RADIUS {
        MAX_STAMP_RADIUS
    } else {
        radius
    }
}

#[derive(Debug)]
pub(crate) struct MeasureGrid {
    pub(super) stamp: StampGrid,
    /// σ of the centroid's Gaussian window: the expected star's own, held to `[1, r/2]` so the
    /// window spans at least a pixel and the stamp at least two of its σ.
    pub(super) window_sigma: f64,
    /// The sky annulus: from where a β = 2.5 Moffat of the expected FWHM holds 99% of its flux, so
    /// its wings lift the sky by under half a percent of the flux, out by a stamp radius.
    pub(super) annulus: AnnulusRadii,
    /// The flux aperture's radius, in pixels: [`APERTURE_FWHM`] of the expected FWHM, unrounded and
    /// held to the stamp's bounds, so it moves continuously with the FWHM where the stamp's radius
    /// steps.
    pub(super) aperture: f64,
    /// The half-width of a star's core about its peak, at least 1: half the expected FWHM, rounded
    /// up. Not half the star's own, as a blob beside a clipped star measures wide and would reach
    /// the clip with the width that marks it no star.
    pub(super) core_radius: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AnnulusRadii {
    pub(super) inner: usize,
    pub(super) outer: usize,
}

impl MeasureGrid {
    #[expect(clippy::cast_sign_loss, reason = "a half-width of at least 1")]
    pub(crate) fn new(expected_fwhm: f32) -> Self {
        let radius = stamp_radius(expected_fwhm);
        let window_sigma = f64::from(fwhm::to_sigma(expected_fwhm)).clamp(1.0, radius as f64 / 2.0);
        Self {
            stamp: StampGrid::new(radius),
            window_sigma,
            annulus: AnnulusRadii::enclosing(f64::from(expected_fwhm), radius),
            aperture: f64::from(expected_fwhm * APERTURE_FWHM)
                .clamp(MIN_STAMP_RADIUS as f64, radius as f64),
            core_radius: (0.5 * expected_fwhm).ceil().max(1.0) as usize,
        }
    }
}

impl AnnulusRadii {
    /// The annulus about a star of `fwhm`, out by `stamp_radius`.
    ///
    /// A Moffat profile of core width α holds `1 − (1 + r²/α²)^(1 − β)` of its flux within `r`,
    /// and its FWHM is `2α·√(2^(1/β) − 1)`; the radius holding a share `f` is then
    /// `FWHM·√((1 − f)^(1/(1 − β)) − 1) / (2·√(2^(1/β) − 1))`, 4.01 FWHM for 99% at β = 2.5. The
    /// inner radius is at least past the stamp.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the radius is a non-negative FWHM times a positive factor"
    )]
    pub(super) fn enclosing(fwhm: f64, stamp_radius: usize) -> Self {
        let beta = ANNULUS_MOFFAT_BETA;
        let core = (1.0 - ANNULUS_ENCLOSED_FLUX).libm_powf(1.0 / (1.0 - beta)) - 1.0;
        let width = fwhm::per_alpha(beta);
        let radius = (fwhm * core.sqrt() / width).ceil() as usize;
        let inner = radius.max(stamp_radius + 1);
        Self {
            inner,
            outer: inner + stamp_radius,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::star_detection::centroid::measure_grid::{AnnulusRadii, MeasureGrid};

    /// FWHM 4: a stamp of ⌈7⌉ = 7, a window of σ 4/2.3548 = 1.699, an annulus from ⌈16.04⌉ = 17
    /// out by 7 to 24, a core of 2. FWHM 1: the smallest stamp, 4, a window held to 1, and an annulus from
    /// past the stamp, 5, to 9, a core of 1. FWHM 20, the widest: a stamp of 35, a window of
    /// σ 20/2.3548 = 8.493, an aperture of 35, a core of 10.
    #[test]
    fn the_grid_follows_the_expected_fwhm() {
        let grid = MeasureGrid::new(4.0);
        assert_eq!(grid.stamp.radius, 7);
        assert!(
            (grid.window_sigma - 1.698_643).abs() < 1e-5,
            "{}",
            grid.window_sigma
        );
        assert_eq!(
            grid.annulus,
            AnnulusRadii {
                inner: 17,
                outer: 24
            }
        );
        assert_eq!(grid.core_radius, 2);
        let narrow = MeasureGrid::new(1.0);
        assert_eq!(narrow.stamp.radius, 4);
        assert_eq!(narrow.window_sigma, 1.0);
        assert_eq!(narrow.annulus, AnnulusRadii { inner: 5, outer: 9 });
        assert_eq!(narrow.core_radius, 1);
        let wide = MeasureGrid::new(20.0);
        assert_eq!(wide.stamp.radius, 35);
        assert!((wide.window_sigma - 8.493_218).abs() < 1e-5);
        assert_eq!(wide.aperture, 35.0);
        assert_eq!(wide.core_radius, 10);
    }
}
