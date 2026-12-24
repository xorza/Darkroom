//! The square of pixels one star is measured over.
//!
//! Every measurement (moments, both profile fits, the covariance) works on a stamp centred on the
//! candidate, so the stamp is where the shared setup lives: the local coordinate grid (built once
//! per detection, not per star), the extracted background-subtracted samples, and the per-pixel
//! inverse-variance weights a noise model implies.

use arrayvec::ArrayVec;
use common::Buffer2;
use glam::{DVec2, USizeVec2};

use crate::math::lm_controller::LmFit;
use crate::star_detection::centroid::measure_grid::MAX_STAMP_RADIUS;
use crate::star_detection::centroid::profile_bounds::MIN_PROFILE_SIGMA;
use crate::star_detection::centroid::profile_problem::{FitData, LmModel};
use crate::star_detection::centroid::star_noise::StarNoise;

pub(super) const MAX_STAMP_SIZE: usize = 2 * MAX_STAMP_RADIUS + 1;

pub(super) const MAX_STAMP_PIXELS: usize = MAX_STAMP_SIZE.pow(2);

/// The square of the residual of `radius` about `pos`.
#[derive(Debug, Clone, Copy)]
pub(super) struct StampAt<'a> {
    pub(super) residual: &'a Buffer2<f32>,
    pub(super) pos: DVec2,
    pub(super) radius: usize,
}

impl StampAt<'_> {
    /// The pixel nearest `pos`, when the stamp lies wholly inside the residual.
    ///
    /// Compared in f64, where `x + r < width` cannot underflow as `x < width − r` would in usize,
    /// and a NaN fails every comparison.
    #[inline]
    #[expect(
        clippy::cast_sign_loss,
        reason = "both coordinates are checked to be at least the radius before the cast"
    )]
    pub(super) fn centre(self) -> Option<USizeVec2> {
        let (x, y) = (self.pos.x.round(), self.pos.y.round());
        let radius = self.radius as f64;
        let inside = x >= radius
            && y >= radius
            && x + radius < self.residual.width() as f64
            && y + radius < self.residual.height() as f64;
        inside.then(|| USizeVec2::new(x as usize, y as usize))
    }
}

/// The stamp's own pixel coordinates, `0..=2r` on each axis, flattened row-major.
///
/// Identical for every candidate of a radius, so built once per detection. Both profile models read
/// the data only through `x - x0` and `y - y0`, so fitting in stamp-local coordinates and shifting
/// the centre back is the same fit, with slightly better-conditioned normal equations.
#[derive(Debug)]
pub(super) struct StampGrid {
    pub(super) x: ArrayVec<f64, MAX_STAMP_PIXELS>,
    pub(super) y: ArrayVec<f64, MAX_STAMP_PIXELS>,
    pub(super) radius: usize,
}

impl StampGrid {
    pub(super) fn new(radius: usize) -> Self {
        let side = 2 * radius + 1;
        let mut x = ArrayVec::new();
        let mut y = ArrayVec::new();
        for row in 0..side {
            for col in 0..side {
                x.push(col as f64);
                y.push(row as f64);
            }
        }
        Self { x, y, radius }
    }
}

/// Stack-allocated stamp data extracted around a star candidate, in an `ArrayVec`.
#[derive(Debug)]
pub(super) struct StampData {
    /// The residual's pixel values, sky not subtracted, row-major over the stamp.
    pub(super) z: ArrayVec<f64, MAX_STAMP_PIXELS>,
    pub(super) peak: f32,
    /// Image position of the stamp's top-left pixel, which [`StampGrid`]'s coordinates are
    /// relative to. Integer-valued, but f64 so shifting a fitted centre back into image
    /// coordinates costs no rounding.
    pub(super) origin: DVec2,
}

/// What a profile fit is fit to: the stamp of `pixels` of `grid`'s radius about `pos`, above the
/// sky `bg`, its pixels' noise `noise`.
///
/// Each pixel is weighted by `1/σ²` of `noise` where it knows the star's own photons, so the
/// shot-noisy bright core doesn't bias the fit. With the background's noise alone every pixel
/// weighs the same, and the fit carries no weights.
#[derive(Debug, Clone, Copy)]
pub(super) struct FitInputs<'a> {
    pub(super) pixels: &'a Buffer2<f32>,
    pub(super) pos: DVec2,
    pub(super) grid: &'a StampGrid,
    pub(super) bg: f32,
    pub(super) noise: StarNoise,
}

/// The smallest amplitude a fit from `seed` may take: a millionth of it, so positive (a profile of
/// zero amplitude has no centre or width to fit) and relative to the star rather than to the
/// data's units. A fit pinned there found no star in the stamp.
pub(super) fn min_amplitude(seed: f64) -> f64 {
    1e-6 * seed
}

/// Gaussian-equivalent width from a stamp's weighted second moments: for a Gaussian
/// `E[r²] = 2σ²`, so `σ = sqrt(E[r²]/2)`, a better L-M seed than a fixed value; 2 px when the
/// stamp holds no light.
///
/// `max_sigma` is the widest profile the optimizer will accept, so the seed lands inside the range
/// its `constrain` enforces rather than spending the first iteration being clamped back. Always at
/// least [`MIN_STAMP_RADIUS`](crate::star_detection::centroid::measure_grid::MIN_STAMP_RADIUS), so
/// the [`MIN_PROFILE_SIGMA`] floor cannot cross it.
pub(super) fn sigma_from_moments(sum_r2: f64, sum_w: f64, max_sigma: f64) -> f64 {
    if sum_w > f64::EPSILON {
        (sum_r2 / sum_w / 2.0)
            .sqrt()
            .clamp(MIN_PROFILE_SIGMA, max_sigma)
    } else {
        2.0
    }
}

/// The per-candidate inputs both profile fits need before the optimizer runs: the stamp, the
/// centre in the stamp's own frame, the inverse-variance weights, and a width seed. The fits differ
/// only in the model they hand to the optimizer and the parameters they read back.
#[derive(Debug)]
pub(super) struct StampFit {
    pub(super) stamp: StampData,
    /// `pos` relative to [`StampData::origin`], the frame the fit runs in.
    pub(super) local_pos: DVec2,
    pub(super) weights: Option<ArrayVec<f64, MAX_STAMP_PIXELS>>,
    pub(super) sigma_est: f64,
    noise: StarNoise,
    sky: f64,
}

impl StampFit {
    /// `None` when the stamp falls outside the frame, or holds too few pixels to constrain `N`
    /// free parameters: a least-squares fit needs strictly more samples than parameters.
    ///
    /// One pass produces all four outputs (pixel values, the peak, the second moments behind
    /// `sigma_est`, and the inverse-variance weights). Computing them per consumer instead costs
    /// three traversals of the same stamp per candidate, on the hottest path in `measure_star`.
    pub(super) fn prepare<const N: usize>(inputs: FitInputs<'_>) -> Option<Self> {
        let FitInputs {
            pixels,
            pos,
            grid,
            bg,
            noise,
        } = inputs;
        let radius = grid.radius;
        let centre = StampAt {
            residual: pixels,
            pos,
            radius,
        }
        .centre()?;
        let stamp_size = 2 * radius + 1;
        if stamp_size * stamp_size <= N {
            return None;
        }
        let weighted = noise.electrons_per_unit.is_some();

        // Moment arms measured from the rounded centre: at column `dx` the offset from the true
        // centre is `dx - frac_x`, the shared grid's coordinate minus `local_pos`, without going
        // through either array.
        let frac_x = pos.x - centre.x as f64;
        let frac_y = pos.y - centre.y as f64;
        let reach = radius as f64;
        let sky = f64::from(bg);

        let mut z = ArrayVec::new();
        // Filled only for a weighted fit; an empty `ArrayVec` costs nothing to carry.
        let mut weights = ArrayVec::new();
        let mut peak = f32::MIN;
        let mut sum_r2 = 0.0f64;
        let mut sum_w = 0.0f64;

        let (x0, y0) = (centre.x - radius, centre.y - radius);
        for (my, y) in (y0..y0 + stamp_size).enumerate() {
            // One bounds check per row, the guard above having established the stamp is inside.
            let row = &pixels.row(y)[x0..x0 + stamp_size];
            let ddy = my as f64 - reach - frac_y;

            for (mx, &value) in row.iter().enumerate() {
                let value64 = f64::from(value);
                z.push(value64);
                peak = peak.max(value);

                let signal = (value64 - sky).max(0.0);
                let ddx = mx as f64 - reach - frac_x;
                sum_r2 += signal * (ddx * ddx + ddy * ddy);
                sum_w += signal;

                if weighted {
                    weights.push(1.0 / noise.variance(value64 - sky));
                }
            }
        }

        let origin = DVec2::new(x0 as f64, y0 as f64);
        Some(Self {
            stamp: StampData { z, peak, origin },
            // The models are translation-invariant, so fitting in the stamp's own frame is the
            // same fit with better-conditioned magnitudes, and the coordinate arrays become the
            // shared grid instead of two per-candidate ramps.
            local_pos: pos - origin,
            weights: weighted.then_some(weights),
            sigma_est: sigma_from_moments(sum_r2, sum_w, radius as f64),
            noise,
            sky,
        })
    }

    /// The optimizer's view of the stamp: coordinate ramps shared across the detection, pixel
    /// values and weights owned per candidate.
    pub(super) fn data<'a>(&'a self, grid: &'a StampGrid) -> FitData<'a> {
        FitData::new([&grid.x, &grid.y, &self.stamp.z], self.weights.as_deref())
    }

    /// Fit `model`, integrated over each pixel, to the stamp from `initial`; `None` when the fit
    /// does not converge.
    ///
    /// The quadrature starts at the order the profile at `initial` needs. A fit that converges to
    /// a profile needing more runs again from its result at that order, until the order suffices;
    /// the order only rises, so this ends by the order the narrowest admitted profile needs.
    pub(super) fn fit<M: LmModel<N>, const N: usize>(
        &mut self,
        model: &mut M,
        grid: &StampGrid,
        initial: [f64; N],
    ) -> Option<LmFit<N>> {
        model.integrate_at(model.sufficient_order(&initial));
        let mut result = self.fit_at_order(model, grid, initial)?;
        loop {
            let needed = model.sufficient_order(&result.params);
            if needed <= model.quadrature().nodes().len() {
                return Some(result);
            }
            model.integrate_at(needed);
            result = self.fit_at_order(model, grid, result.params)?;
        }
    }

    /// One fit at the model's quadrature.
    ///
    /// A weighted fit that converged then runs once more, each weight taken from the first fit's
    /// model value instead of the observed pixel, starting where the first ended. Weights from the
    /// data give a pixel that fluctuated low a smaller variance and so a larger weight (Neyman's
    /// χ²), which biases amplitude and width low; one pass of iteratively reweighted least squares
    /// replaces that noise with the much smaller error of the first fit. A failed first fit has no
    /// model to reweight from, and a failed second one leaves the first.
    fn fit_at_order<M: LmModel<N>, const N: usize>(
        &mut self,
        model: &M,
        grid: &StampGrid,
        initial: [f64; N],
    ) -> Option<LmFit<N>> {
        let first = model.fit(self.data(grid), initial)?;
        if self.weights.is_none() {
            return Some(first);
        }
        let from_model = self
            .variances(model, grid, &first.params)
            .iter()
            .map(|variance| 1.0 / variance)
            .collect();
        let observed = self.weights.replace(from_model);
        let second = model.fit(self.data(grid), first.params);
        if second.is_none() {
            // [`Self::pos_sigma`] reads the weights the fit it is given ran with.
            self.weights = observed;
        }
        Some(second.unwrap_or(first))
    }

    /// Each pixel's variance with the star `model` at `params`.
    fn variances<M: LmModel<N>, const N: usize>(
        &self,
        model: &M,
        grid: &StampGrid,
        params: &[f64; N],
    ) -> ArrayVec<f64, MAX_STAMP_PIXELS> {
        let mut variances = self.stamp.z.clone();
        model.batch_evaluate(self.data(grid), params, &mut variances);
        for variance in &mut variances {
            *variance = self.noise.variance(*variance - self.sky);
        }
        variances
    }

    /// The position σ of `fit`, `√((σ_x² + σ_y²)/2)` of its first two parameters, the centre, from
    /// the covariance `H⁻¹·M·H⁻¹` with `H = JᵀWJ` and `M = JᵀW·Σ·WJ`, `Σ` the pixels' own variances
    /// (White, [Econometrica 48, 817](https://doi.org/10.2307/1912934)). It holds whatever the
    /// weights, where `H⁻¹·χ²/(n − p)` counts a star unlike the model as noise and, unweighted,
    /// misses the photons of the core. `None` when the Hessian at the solution is singular.
    pub(super) fn pos_sigma<M: LmModel<N>, const N: usize>(
        &self,
        model: &M,
        grid: &StampGrid,
        fit: &LmFit<N>,
    ) -> Option<f64> {
        let inverse = fit.inverse_hessian?;
        // `M` is the Hessian at the weights `w²·σ²`.
        let mut scores = self.variances(model, grid, &fit.params);
        if let Some(weights) = &self.weights {
            for (score, weight) in scores.iter_mut().zip(weights) {
                *score *= weight * weight;
            }
        }
        let data = FitData::new([&grid.x, &grid.y, &self.stamp.z], Some(&scores));
        let meat = model
            .batch_build_normal_equations(data, &fit.params)
            .hessian;
        let variance = |axis: usize| -> f64 {
            let row = &inverse[axis];
            row.iter()
                .zip(&meat)
                .map(|(&left, meat)| {
                    left * meat
                        .iter()
                        .zip(row)
                        .map(|(m, right)| m * right)
                        .sum::<f64>()
                })
                .sum()
        };
        Some(f64::midpoint(variance(0), variance(1)).sqrt())
    }

    /// Amplitude seed: the stamp's peak above the sky; `None` when the peak is not above it and
    /// the stamp holds no star to fit.
    pub(super) fn amplitude_seed(&self) -> Option<f64> {
        let seed = f64::from(self.stamp.peak) - self.sky;
        (seed > 0.0).then_some(seed)
    }

    pub(super) fn to_image(&self, x0: f64, y0: f64) -> DVec2 {
        DVec2::new(x0, y0) + self.stamp.origin
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use common::Buffer2;
    use glam::DVec2;

    use crate::math::lm_controller::{LmFit, NormalEquations};
    use crate::math::pixel_quadrature::PixelQuadrature;
    use crate::star_detection::centroid::profile_problem::{FitData, LmModel};
    use crate::star_detection::centroid::stamp::{FitInputs, StampFit, StampGrid};
    use crate::star_detection::centroid::star_noise::StarNoise;

    /// A model whose every pixel is 3, and whose first `converging` fits converge.
    #[derive(Debug)]
    struct Stub {
        converging: Cell<usize>,
    }

    impl LmModel<1> for Stub {
        fn quadrature(&self) -> &PixelQuadrature {
            unreachable!()
        }

        fn integrate_at(&mut self, _: usize) {
            unreachable!()
        }

        fn sufficient_order(&self, _: &[f64; 1]) -> usize {
            unreachable!()
        }

        fn constrain(&self, _: &mut [f64; 1]) {
            unreachable!()
        }

        fn batch_build_normal_equations(&self, _: FitData<'_>, _: &[f64; 1]) -> NormalEquations<1> {
            unreachable!()
        }

        fn batch_compute_chi2(&self, _: FitData<'_>, _: &[f64; 1]) -> f64 {
            unreachable!()
        }

        fn batch_evaluate(&self, _: FitData<'_>, _: &[f64; 1], out: &mut [f64]) {
            out.fill(3.0);
        }

        fn fit(&self, _: FitData<'_>, initial: [f64; 1]) -> Option<LmFit<1>> {
            let left = self.converging.get().checked_sub(1)?;
            self.converging.set(left);
            Some(LmFit {
                params: [initial[0] + 1.0],
                iterations: 1,
                inverse_hessian: None,
            })
        }
    }

    /// The weights stand for the fit returned: of the pixels, `1/(σ² + 1/G)` = 1/(1 + 1/4) = 0.8 at
    /// a signal of 1, where the second fit fails, and of the first fit's model, 1/(1 + 3/4) = 4/7,
    /// where it converges.
    #[test]
    fn the_weights_are_those_the_returned_fit_ran_with() {
        let grid = StampGrid::new(2);
        let pixels = Buffer2::new_filled((9, 9), 1.0f32);
        for (converging, param, weight) in [(1, 1.0, 0.8), (2, 2.0, 1.0 / 1.75)] {
            let mut fit = StampFit::prepare::<1>(FitInputs {
                pixels: &pixels,
                pos: DVec2::splat(4.0),
                grid: &grid,
                bg: 0.0,
                noise: StarNoise {
                    bg_sigma: 1.0,
                    electrons_per_unit: Some(4.0),
                },
            })
            .unwrap();
            let model = Stub {
                converging: Cell::new(converging),
            };
            let result = fit.fit_at_order(&model, &grid, [0.0]).unwrap();
            assert_eq!(result.params, [param]);
            assert_eq!(fit.weights.unwrap().as_slice(), [weight; 25]);
        }
    }
}
