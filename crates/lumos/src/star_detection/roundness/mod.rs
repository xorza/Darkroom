//! The DAOFIND roundness metrics.

use common::Libm;
use serde::{Deserialize, Serialize};

/// The pair of DAOFIND roundness metrics measured for one source, as photutils'
/// `DAOStarFinder` defines them.
///
/// Both are zero for a circular, symmetric source, and they catch different departures from it,
/// which is why they travel together. Both read DAOFIND's cutout about the centre pixel, of radius
/// `max(2, ⌊1.5σ⌋)` for the expected PSF's σ, so a neighbour a few FWHM away does not reach them.
/// Both read the unconvolved samples: DAOFIND takes SROUND from the convolved ones, which read a
/// round star's sub-pixel phase more strongly — up to 0.45 at FWHM 2, against 0.36 here.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Roundness {
    /// GROUND, photutils' `roundness2`: `2·(Hx − Hy)/(Hx + Hy)`, where `Hx` and `Hy` are the
    /// heights of the expected PSF fitted, with a free sky, to the cutout's weighted x and y
    /// marginals. Circular → 0, extended along x → negative, along y → positive.
    pub ground: f32,
    /// SROUND, photutils' `roundness1`: `2·(−Q₁ + Q₂ − Q₃ + Q₄)/Σ|v|` over the four pinwheel
    /// quadrants of the cutout about its centre pixel, which is left out. A shift of the source
    /// adds to two quadrants of opposite sign alike, so it cancels to first order; elongation
    /// along an axis or a diagonal fills two quadrants of one sign.
    pub sround: f32,
}

/// DAOFIND's cutout reaches 1.5σ of the expected PSF, and two pixels at the least.
const CUTOUT_SIGMAS: f64 = 1.5;
const MIN_CUTOUT_RADIUS: usize = 2;

impl Roundness {
    /// The metrics of a round source.
    pub(crate) const ROUND: Self = Self {
        ground: 0.0,
        sround: 0.0,
    };

    /// Both metrics of a source's DAOFIND cutout for a PSF of `psf_sigma`, the Gaussian GROUND fits,
    /// each pixel read by `sample` at its `(dx, dy)` from the source's centre pixel; `None` when a
    /// marginal holds no positive height above its sky, as DAOFIND rejects such a source.
    pub(crate) fn measure(psf_sigma: f64, sample: impl Fn(isize, isize) -> f64) -> Option<Self> {
        let cutout = Cutout {
            sample,
            radius: cutout_radius(psf_sigma),
            psf_sigma,
        };
        let hx = cutout.marginal_height(Axis::X)?;
        let hy = cutout.marginal_height(Axis::Y)?;
        Some(Self {
            ground: (2.0 * (hx - hy) / (hx + hy)) as f32,
            sround: cutout.pinwheel() as f32,
        })
    }
}

/// How far the cutout reaches from its centre pixel for a PSF of `psf_sigma`.
#[expect(
    clippy::cast_sign_loss,
    reason = "a PSF σ is positive, and photutils truncates its radius the same way"
)]
pub(crate) fn cutout_radius(psf_sigma: f64) -> usize {
    ((CUTOUT_SIGMAS * psf_sigma) as usize).max(MIN_CUTOUT_RADIUS)
}

/// The axis a marginal runs along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
}

struct Cutout<F> {
    sample: F,
    radius: usize,
    psf_sigma: f64,
}

impl<F: Fn(isize, isize) -> f64> Cutout<F> {
    fn at(&self, row: usize, col: usize) -> f64 {
        let from_centre = |at: usize| at.cast_signed() - self.radius.cast_signed();
        (self.sample)(from_centre(col), from_centre(row))
    }

    /// `2·(−Q₁ + Q₂ − Q₃ + Q₄)/Σ|v|`, with the centre pixel left out. Rows and columns from the
    /// cutout's corner, the centre at `c`: Q₁ rows `≤ c`, columns `> c`; Q₂ rows `< c`, columns
    /// `≤ c`; Q₃ rows `≥ c`, columns `< c`; Q₄ rows `> c`, columns `≥ c`. Each takes one half-axis,
    /// so the four tile the cutout.
    fn pinwheel(&self) -> f64 {
        let c = self.radius;
        let size = 2 * c + 1;
        let (mut signed, mut absolute) = (0.0f64, 0.0f64);
        for row in 0..size {
            for col in 0..size {
                if row == c && col == c {
                    continue;
                }
                let value = self.at(row, col);
                let sign = if row <= c && col > c {
                    -1.0
                } else if row < c && col <= c {
                    1.0
                } else if row >= c && col < c {
                    -1.0
                } else {
                    1.0
                };
                signed += sign * value;
                absolute += value.abs();
            }
        }
        if absolute > 0.0 {
            2.0 * signed / absolute
        } else {
            0.0
        }
    }

    /// The height of the expected PSF fitted to the cutout's marginal along `axis`, by DAOFIND's
    /// weighted linear least squares with a free sky: each pixel weighs `c + 1 − |i − c|` along
    /// both axes, the marginal sums the other axis under its weights, and the height solves
    /// `marginal ≈ sky + h·psf_marginal` with the weights along `axis`. `None` when the height is
    /// not positive.
    fn marginal_height(&self, axis: Axis) -> Option<f64> {
        let c = self.radius;
        let size = 2 * c + 1;
        let triangle = |i: usize| (c + 1 - i.abs_diff(c)) as f64;
        let inv_two_sigma_sq = 1.0 / (2.0 * self.psf_sigma * self.psf_sigma);
        let gaussian = |i: usize| {
            let d = i.abs_diff(c) as f64;
            (-d * d * inv_two_sigma_sq).libm_exp()
        };
        // The PSF is separable, so its weighted marginal is its profile along `axis` times one sum.
        let across: f64 = (0..size).map(|j| gaussian(j) * triangle(j)).sum();
        let (mut weights, mut psf, mut psf_sq, mut data, mut data_psf) =
            (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for i in 0..size {
            let marginal: f64 = (0..size)
                .map(|j| {
                    let value = match axis {
                        Axis::X => self.at(j, i),
                        Axis::Y => self.at(i, j),
                    };
                    value * triangle(j)
                })
                .sum();
            let profile = gaussian(i) * across;
            let weight = triangle(i);
            weights += weight;
            psf += weight * profile;
            psf_sq += weight * profile * profile;
            data += weight * marginal;
            data_psf += weight * marginal * profile;
        }
        let numerator = data_psf - data * psf / weights;
        let denominator = psf_sq - psf * psf / weights;
        (numerator > 0.0 && denominator > 0.0).then_some(numerator / denominator)
    }
}

#[cfg(test)]
mod tests;
