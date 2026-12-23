//! Polynomial distortion correction in the form of SIP (Simple Imaging Polynomial).
//!
//! FITS WCS headers carry SIP's polynomials (Shupe et al. 2005) from pixels to intermediate world
//! coordinates. This uses their form between two frames instead: it corrects reference pixels
//! before the linear transform, holds the coefficients in coordinates normalized about
//! `SipModel::origin`, and has no inverse polynomial (`AP`/`BP`). It is not a WCS SIP solution.
//!
//! # Model
//!
//! Pixel coordinates (u, v) relative to a reference point are corrected by a 2D polynomial before
//! the linear transform, up to an affine map:
//!
//! ```text
//! u' = u + Σ A_pq * u^p * v^q    (for 2 ≤ p+q ≤ order)
//! v' = v + Σ B_pq * u^p * v^q    (for 2 ≤ p+q ≤ order)
//! ```
//!
//! Linear terms (p+q < 2) are excluded because the linear transform captures them.
//!
//! # Coefficient counts by order
//!
//! | Order | Terms per axis | Description |
//! |-------|---------------|-------------|
//! | 2     | 3             | Barrel/pincushion (u², uv, v²) |
//! | 3     | 7             | + mustache distortion |
//! | 4     | 12            | + higher-order |
//! | 5     | 18            | Full SIP (HST-level) |

pub(crate) mod sip_order;

use arrayvec::ArrayVec;
use common::Libm;
use glam::{DMat2, DVec2};
use nalgebra::DMatrix;

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::math::lstsq::Lstsq;
use crate::registration::distortion::sip::sip_order::SipOrder;
use crate::registration::point_normalization::PointNormalization;
use crate::registration::transform::Transform;
use crate::registration::transform::linear_model::LinearModel;

/// The highest order a polynomial holds.
const MAX_ORDER: usize = SipOrder::Five.get();

const MAX_TERMS: usize = SipOrder::Five.term_count();

/// Configuration for SIP polynomial fitting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SipConfig {
    /// The highest polynomial order. A fixed linear model is fitted under exactly this one, and
    /// `Auto` chooses among every order up to it. Default: 4.
    pub max_order: SipOrder,

    /// The polynomial's origin, typically the image centre: coordinates are taken relative to it.
    /// `None` takes the centre of the reference catalog's bounding box, which every frame
    /// registered to that reference shares.
    pub reference_point: Option<DVec2>,
}

impl Default for SipConfig {
    fn default() -> Self {
        Self {
            max_order: SipOrder::Four,
            reference_point: None,
        }
    }
}

impl SipConfig {
    pub(crate) fn validate(&self) -> Result<(), InvalidConfigField> {
        if let Some(reference_point) = self.reference_point {
            ConfigField::new("SIP reference_point x", reference_point.x).finite()?;
            ConfigField::new("SIP reference_point y", reference_point.y).finite()?;
        }
        Ok(())
    }
}

/// SIP polynomial distortion correction.
///
/// Holds the forward correction polynomials: the correction (du, dv) of pixel coordinates (u, v)
/// relative to the reference point, applied before the linear transform. Coefficients are stored in
/// normalized coordinates for numerical stability.
#[derive(Debug, Clone)]
pub struct SipPolynomial {
    norm: PointNormalization,
    order: SipOrder,
    coeffs_u: ArrayVec<f64, MAX_TERMS>,
    coeffs_v: ArrayVec<f64, MAX_TERMS>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SipModel {
    pub(crate) order: SipOrder,
    pub(crate) origin: DVec2,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SipPairs<'a> {
    pub(crate) reference: &'a [DVec2],
    pub(crate) target: &'a [DVec2],
    pub(crate) weights: &'a [f64],
}

#[derive(Debug, Clone)]
pub(crate) struct SipFit {
    pub(crate) transform: Transform,
    pub(crate) sip: SipPolynomial,
}

/// The pairs a SIP fit solves over, with the polynomial's terms and normalization.
#[derive(Debug)]
struct SipSystem<'a> {
    pairs: SipPairs<'a>,
    order: SipOrder,
    norm: PointNormalization,
}

/// A joint fit's solution in pixels: the warp `A·r + t₀ + H(u)` as its linear part `A`, constant
/// `t₀` and per-term coefficients `h` of `H`.
#[derive(Debug)]
struct JointSolution {
    linear: DMat2,
    constant: DVec2,
    h: Vec<DVec2>,
}

impl SipPolynomial {
    /// A transform of `model` and its correction `sip`, fitted together to the joint optimum, as
    /// astrometry.net's `fit_sip_wcs` does. A correction `c` carried through a linear part `A` adds
    /// `A·c`, so with `H = A·c` the warp `A·r + t₀ + H(u)` is linear in everything but a rotation's
    /// angle, and `c` is `A⁻¹·H`.
    ///
    /// A translation holds `A = I`, a similarity `A = [a −b; b a]`, an affine map frees `A`. A
    /// rotation's angle is in closed form ([`SipSystem::fit_rotation`]). A homography has no SIP
    /// fit: see [`LinearModel`]. `None` when the pairs do not determine the fit, or its linear
    /// part is singular.
    pub(crate) fn fit_with(
        model: LinearModel,
        pairs: SipPairs<'_>,
        sip: SipModel,
    ) -> Option<SipFit> {
        let system = SipSystem::new(pairs, sip);
        match model {
            LinearModel::Translation => system.fit_fixed(LinearModel::Translation, DMat2::IDENTITY),
            LinearModel::Euclidean => system.fit_rotation(),
            LinearModel::Similarity => system.fit_similarity(),
            LinearModel::Affine => system.fit_affine(),
        }
    }

    pub const fn order(&self) -> SipOrder {
        self.order
    }

    pub fn correct(&self, p: DVec2) -> DVec2 {
        p + self.correction_at(p)
    }

    /// The Jacobian of [`Self::correct`] at `p`: the identity plus the polynomial's derivative.
    pub fn jacobian(&self, p: DVec2) -> DMat2 {
        self.local(p).jacobian
    }

    /// [`Self::correct`] and [`Self::jacobian`] at `p` from one set of powers, as a Newton step
    /// takes both.
    ///
    /// The correction is `s·P((p − p₀)/s)` in normalized coordinates, so the scale cancels and its
    /// derivative is `P`'s: `∂(uᵖvᵠ)/∂u = p·uᵖ⁻¹vᵠ`. Columns are the images of the x and y steps.
    pub(crate) fn local(&self, p: DVec2) -> SipLocal {
        let powers = MonomialPowers::at(self.norm.normalize(p));
        let mut value = DVec2::ZERO;
        let mut d_du = DVec2::ZERO;
        let mut d_dv = DVec2::ZERO;
        for (i, &(pu, pv)) in self.order.terms().iter().enumerate() {
            let coefficients = DVec2::new(self.coeffs_u[i], self.coeffs_v[i]);
            value += coefficients * (powers.u[pu] * powers.v[pv]);
            if pu > 0 {
                d_du += coefficients * (pu as f64 * powers.u[pu - 1] * powers.v[pv]);
            }
            if pv > 0 {
                d_dv += coefficients * (pv as f64 * powers.u[pu] * powers.v[pv - 1]);
            }
        }
        SipLocal {
            corrected: p + self.norm.denormalize_delta(value),
            jacobian: DMat2::from_cols(DVec2::X + d_du, DVec2::Y + d_dv),
        }
    }

    /// The correction along pixel row `y`, as two polynomials in `u` alone.
    ///
    /// With `v` fixed, `Σ cₚᵩ·uᵖ·vᵠ` is `Σₚ (Σᵩ cₚᵩ·vᵠ)·uᵖ`: the inner sums are taken once per row,
    /// so each pixel costs one Horner pass of `order` steps per axis. Exact as algebra; rounds
    /// differently from [`Self::correct`] in the last bits.
    pub(crate) fn row(&self, y: f64) -> SipRow {
        let v = self.norm.normalize(DVec2::new(0.0, y)).y;
        let order = self.order.get();
        let mut v_powers = [1.0; MAX_ORDER + 1];
        for k in 1..=MAX_ORDER {
            v_powers[k] = v_powers[k - 1] * v;
        }
        let mut coefficients = [DVec2::ZERO; MAX_ORDER + 1];
        for (i, &(p, q)) in self.order.terms().iter().enumerate() {
            coefficients[p] += DVec2::new(self.coeffs_u[i], self.coeffs_v[i]) * v_powers[q];
        }
        SipRow {
            y,
            center_x: self.norm.center().x,
            scale: self.norm.scale(),
            order,
            coefficients,
        }
    }

    fn correction_at(&self, p: DVec2) -> DVec2 {
        let terms = self.order.terms();
        let mut basis = [0.0; MAX_TERMS];
        evaluate_basis(self.norm.normalize(p), terms, &mut basis[..terms.len()]);

        let mut du = 0.0;
        let mut dv = 0.0;
        for (i, &b) in basis[..terms.len()].iter().enumerate() {
            du += self.coeffs_u[i] * b;
            dv += self.coeffs_v[i] * b;
        }

        self.norm.denormalize_delta(DVec2::new(du, dv))
    }
}

impl<'a> SipSystem<'a> {
    fn new(pairs: SipPairs<'a>, sip: SipModel) -> Self {
        Self {
            pairs,
            order: sip.order,
            norm: PointNormalization::around(pairs.reference, sip.origin),
        }
    }

    /// The solved warp and its correction `A⁻¹·H`, with the transform typed as the fitted `model`.
    fn assemble(&self, model: LinearModel, solution: JointSolution) -> Option<SipFit> {
        let JointSolution {
            linear,
            constant,
            h,
        } = solution;
        let determinant = linear.determinant();
        if determinant == 0.0 || !determinant.is_finite() {
            return None;
        }
        // The correction is held in normalized units, `scale` times smaller than in pixels.
        let inverse = linear.inverse() * (1.0 / self.norm.scale());
        let mut coeffs_u = ArrayVec::new();
        let mut coeffs_v = ArrayVec::new();
        for &term in &h {
            let coefficient = inverse * term;
            coeffs_u.push(coefficient.x);
            coeffs_v.push(coefficient.y);
        }
        let angle = linear.x_axis.y.libm_atan2(linear.x_axis.x);
        let transform = match model {
            LinearModel::Translation => Transform::translation(constant),
            LinearModel::Euclidean => Transform::euclidean(constant, angle),
            LinearModel::Similarity => {
                Transform::similarity(constant, angle, linear.x_axis.length())
            }
            LinearModel::Affine => Transform::affine([
                linear.x_axis.x,
                linear.y_axis.x,
                constant.x,
                linear.x_axis.y,
                linear.y_axis.y,
                constant.y,
            ]),
        };
        transform.is_valid().then(|| SipFit {
            transform,
            sip: SipPolynomial {
                norm: self.norm,
                order: self.order,
                coeffs_u,
                coeffs_v,
            },
        })
    }

    /// The weighted design of the constant and the terms, one row a pair.
    fn constant_and_terms(&self) -> DMatrix<f64> {
        let k = self.order.term_count();
        let mut design = DMatrix::zeros(self.pairs.reference.len(), 1 + k);
        let mut basis = [0.0; MAX_TERMS];
        for (row, (&r, &w)) in self
            .pairs
            .reference
            .iter()
            .zip(self.pairs.weights)
            .enumerate()
        {
            let root = w.sqrt();
            evaluate_basis(self.norm.normalize(r), self.order.terms(), &mut basis[..k]);
            design[(row, 0)] = root;
            for (col, &value) in basis[..k].iter().enumerate() {
                design[(row, 1 + col)] = root * value;
            }
        }
        design
    }

    /// With the pixel linear part held at `linear`, one weighted solve per axis on `t − A·r`.
    fn fit_fixed(&self, model: LinearModel, linear: DMat2) -> Option<SipFit> {
        let mut rhs = DMatrix::zeros(self.pairs.reference.len(), 2);
        for (row, ((&r, &t), &w)) in self
            .pairs
            .reference
            .iter()
            .zip(self.pairs.target)
            .zip(self.pairs.weights)
            .enumerate()
        {
            let rest = w.sqrt() * (t - linear * r);
            rhs[(row, 0)] = rest.x;
            rhs[(row, 1)] = rest.y;
        }
        let solution = Lstsq::new(self.constant_and_terms()).solve(&rhs)?;
        self.held(model, linear, |row| {
            DVec2::new(solution[(row, 0)], solution[(row, 1)])
        })
    }

    /// The rotation's joint fit, its angle in closed form. With the angle held, the constant and
    /// the terms are a weighted linear solve shared by both axes, so the profiled χ² is
    /// `Σw|P(R(θ)·r − t)|²`, `P` the weighted projector off the constant and the terms. `P`
    /// commutes with the rotation, so with `r̃ = P·r` and `t̃ = P·t` the χ² is a constant less
    /// `2·(C·cos θ + S·sin θ)`, `C = Σw·r̃·t̃` and `S = Σw·r̃ × t̃`, least at `θ = atan2(S, C)`:
    /// the Procrustes rotation (Schönemann 1966). The solution for `t − R·r` is `t`'s less `R`
    /// times `r`'s, so one solve serves the angle and the rest.
    fn fit_rotation(&self) -> Option<SipFit> {
        let n = self.pairs.reference.len();
        let mut rhs = DMatrix::zeros(n, 4);
        for (row, ((&r, &t), &w)) in self
            .pairs
            .reference
            .iter()
            .zip(self.pairs.target)
            .zip(self.pairs.weights)
            .enumerate()
        {
            let root = w.sqrt();
            for (col, value) in [r.x, r.y, t.x, t.y].into_iter().enumerate() {
                rhs[(row, col)] = root * value;
            }
        }
        let design = self.constant_and_terms();
        let solution = Lstsq::new(design.clone()).solve(&rhs)?;
        let projected = &rhs - &design * &solution;
        let (mut c, mut s) = (0.0, 0.0);
        for row in 0..n {
            let r = DVec2::new(projected[(row, 0)], projected[(row, 1)]);
            let t = DVec2::new(projected[(row, 2)], projected[(row, 3)]);
            c += r.dot(t);
            s += r.perp_dot(t);
        }
        let (sin, cos) = s.libm_atan2(c).libm_sin_cos();
        let linear = DMat2::from_cols_array(&[cos, sin, -sin, cos]);
        self.held(LinearModel::Euclidean, linear, |row| {
            let r = DVec2::new(solution[(row, 0)], solution[(row, 1)]);
            DVec2::new(solution[(row, 2)], solution[(row, 3)]) - linear * r
        })
    }

    /// The fit of `model` with its linear part held at `linear`: constant in row 0 of `solved`,
    /// terms after.
    fn held(
        &self,
        model: LinearModel,
        linear: DMat2,
        solved: impl Fn(usize) -> DVec2,
    ) -> Option<SipFit> {
        self.assemble(
            model,
            JointSolution {
                linear,
                constant: solved(0),
                h: (1..=self.order.term_count()).map(solved).collect(),
            },
        )
    }

    /// `A = [a −b; b a]`: the two shared coefficients couple the axes, so one solve takes both
    /// rows.
    fn fit_similarity(&self) -> Option<SipFit> {
        let k = self.order.term_count();
        let n = self.pairs.reference.len();
        let mut design = DMatrix::zeros(2 * n, 4 + 2 * k);
        let mut rhs = DMatrix::zeros(2 * n, 1);
        let mut basis = [0.0; MAX_TERMS];
        for (i, ((&r, &t), &w)) in self
            .pairs
            .reference
            .iter()
            .zip(self.pairs.target)
            .zip(self.pairs.weights)
            .enumerate()
        {
            let root = w.sqrt();
            let u = self.norm.normalize(r);
            evaluate_basis(u, self.order.terms(), &mut basis[..k]);
            let (x, y) = (2 * i, 2 * i + 1);
            design[(x, 0)] = root;
            design[(y, 1)] = root;
            design[(x, 2)] = root * u.x;
            design[(x, 3)] = -root * u.y;
            design[(y, 2)] = root * u.y;
            design[(y, 3)] = root * u.x;
            for (col, &value) in basis[..k].iter().enumerate() {
                design[(x, 4 + col)] = root * value;
                design[(y, 4 + k + col)] = root * value;
            }
            rhs[(x, 0)] = root * t.x;
            rhs[(y, 0)] = root * t.y;
        }
        let solution = Lstsq::new(design).solve(&rhs)?;
        let (a, b) = (solution[(2, 0)], solution[(3, 0)]);
        let linear =
            DMat2::from_cols(DVec2::new(a, b), DVec2::new(-b, a)) * (1.0 / self.norm.scale());
        let constant = DVec2::new(solution[(0, 0)], solution[(1, 0)]) - linear * self.norm.center();
        let h: Vec<DVec2> = (0..k)
            .map(|i| DVec2::new(solution[(4 + i, 0)], solution[(4 + k + i, 0)]))
            .collect();
        self.assemble(
            LinearModel::Similarity,
            JointSolution {
                linear,
                constant,
                h,
            },
        )
    }

    /// A free `A`: one weighted solve per axis of the full polynomial, linear terms included.
    fn fit_affine(&self) -> Option<SipFit> {
        let k = self.order.term_count();
        let n = self.pairs.reference.len();
        let mut design = DMatrix::zeros(n, 3 + k);
        let mut rhs = DMatrix::zeros(n, 2);
        let mut basis = [0.0; MAX_TERMS];
        for (row, ((&r, &t), &w)) in self
            .pairs
            .reference
            .iter()
            .zip(self.pairs.target)
            .zip(self.pairs.weights)
            .enumerate()
        {
            let root = w.sqrt();
            let u = self.norm.normalize(r);
            evaluate_basis(u, self.order.terms(), &mut basis[..k]);
            design[(row, 0)] = root;
            design[(row, 1)] = root * u.x;
            design[(row, 2)] = root * u.y;
            for (col, &value) in basis[..k].iter().enumerate() {
                design[(row, 3 + col)] = root * value;
            }
            rhs[(row, 0)] = root * t.x;
            rhs[(row, 1)] = root * t.y;
        }
        let solution = Lstsq::new(design).solve(&rhs)?;
        // In pixels the linear part is the normalized one over the scale, about the origin.
        let linear = DMat2::from_cols(
            DVec2::new(solution[(1, 0)], solution[(1, 1)]),
            DVec2::new(solution[(2, 0)], solution[(2, 1)]),
        ) * (1.0 / self.norm.scale());
        let constant = DVec2::new(solution[(0, 0)], solution[(0, 1)]) - linear * self.norm.center();
        let h: Vec<DVec2> = (0..k)
            .map(|i| DVec2::new(solution[(3 + i, 0)], solution[(3 + i, 1)]))
            .collect();
        self.assemble(
            LinearModel::Affine,
            JointSolution {
                linear,
                constant,
                h,
            },
        )
    }
}

/// [`SipPolynomial::local`]: the corrected point and the correction's Jacobian there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SipLocal {
    pub(crate) corrected: DVec2,
    pub(crate) jacobian: DMat2,
}

/// [`SipPolynomial::row`]: the correction along one pixel row, its coefficients collapsed to `u`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SipRow {
    y: f64,
    center_x: f64,
    scale: f64,
    order: usize,
    /// `Σᵩ cₚᵩ·vᵠ` for each power `p` of `u`, both axes.
    coefficients: [DVec2; MAX_ORDER + 1],
}

impl SipRow {
    /// The corrected point of pixel column `x` on this row.
    #[inline]
    pub(crate) fn correct(&self, x: f64) -> DVec2 {
        let u = (x - self.center_x) / self.scale;
        let correction = self.coefficients[..=self.order]
            .iter()
            .rev()
            .fold(DVec2::ZERO, |sum, &coefficient| sum * u + coefficient);
        DVec2::new(x, self.y) + correction * self.scale
    }
}

/// The powers `u⁰..u^MAX_ORDER` and `v⁰..v^MAX_ORDER` of one normalized point, by repeated
/// multiplication.
#[derive(Debug, Clone, Copy)]
struct MonomialPowers {
    u: [f64; MAX_ORDER + 1],
    v: [f64; MAX_ORDER + 1],
}

impl MonomialPowers {
    #[inline]
    fn at(uv: DVec2) -> Self {
        let mut powers = Self {
            u: [1.0; MAX_ORDER + 1],
            v: [1.0; MAX_ORDER + 1],
        };
        for k in 1..=MAX_ORDER {
            powers.u[k] = powers.u[k - 1] * uv.x;
            powers.v[k] = powers.v[k - 1] * uv.y;
        }
        powers
    }
}

/// Every monomial `u^p·v^q` of `terms` at a normalized point, one multiply per term over its
/// [`MonomialPowers`].
#[inline]
fn evaluate_basis(uv: DVec2, terms: &[(usize, usize)], basis: &mut [f64]) {
    let powers = MonomialPowers::at(uv);
    for (value, &(p, q)) in basis.iter_mut().zip(terms) {
        *value = powers.u[p] * powers.v[q];
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use super::*;
    use crate::registration::transform::TransformType;
    use common::USize2;

    /// A fit's u and v coefficients.
    #[derive(Debug)]
    struct Coefficients {
        u: ArrayVec<f64, MAX_TERMS>,
        v: ArrayVec<f64, MAX_TERMS>,
    }

    impl SipModel {
        /// The correction this model fits under `transform` from `reference` onto `target`, every
        /// pair weighed alike.
        pub(crate) fn fitted_under(
            self,
            transform: &Transform,
            reference: &[DVec2],
            target: &[DVec2],
        ) -> SipPolynomial {
            let weights = vec![1.0; reference.len()];
            let pairs = SipPairs {
                reference,
                target,
                weights: &weights,
            };
            SipPolynomial::fit_under(transform, pairs, self).expect("a fixture's pairs fit")
        }
    }

    impl SipSystem<'_> {
        /// The u and v coefficients apart, on the reference-frame targets `J⁻¹·(t − T(r))` at
        /// weights `w·|det J|`.
        fn conformal(&self, transform: &Transform) -> Option<Coefficients> {
            let k = self.order.term_count();
            let n = self.pairs.reference.len();
            let mut design = DMatrix::zeros(n, k);
            let mut rhs = DMatrix::zeros(n, 2);
            let mut basis = [0.0; MAX_TERMS];
            for (row, ((&r, &t), &w)) in self
                .pairs
                .reference
                .iter()
                .zip(self.pairs.target)
                .zip(self.pairs.weights)
                .enumerate()
            {
                let jacobian = transform.jacobian(r);
                let root = (w * jacobian.determinant().abs()).sqrt();
                evaluate_basis(self.norm.normalize(r), self.order.terms(), &mut basis[..k]);
                let target = self
                    .norm
                    .normalize_delta(jacobian.inverse() * (t - transform.apply(r)));
                for (col, &value) in basis[..k].iter().enumerate() {
                    design[(row, col)] = root * value;
                }
                rhs[(row, 0)] = root * target.x;
                rhs[(row, 1)] = root * target.y;
            }
            let solution = Lstsq::new(design).solve(&rhs)?;
            Some(Coefficients {
                u: solution.column(0).iter().copied().collect(),
                v: solution.column(1).iter().copied().collect(),
            })
        }

        /// Both coefficient sets in one system: each pair's two rows are `√w·J` applied to the
        /// correction's basis, against `√w·(t − T(r))`.
        fn coupled(&self, transform: &Transform) -> Option<Coefficients> {
            let k = self.order.term_count();
            let n = self.pairs.reference.len();
            let mut design = DMatrix::zeros(2 * n, 2 * k);
            let mut rhs = DMatrix::zeros(2 * n, 1);
            let mut basis = [0.0; MAX_TERMS];
            for (i, ((&r, &t), &w)) in self
                .pairs
                .reference
                .iter()
                .zip(self.pairs.target)
                .zip(self.pairs.weights)
                .enumerate()
            {
                let root = w.sqrt();
                evaluate_basis(self.norm.normalize(r), self.order.terms(), &mut basis[..k]);
                let jacobian = transform.jacobian(r);
                // Normalized correction is `scale` times smaller than in pixels: divide the
                // residual by the scale instead of multiplying every column.
                let residual = self.norm.normalize_delta(t - transform.apply(r));
                for (col, &value) in basis[..k].iter().enumerate() {
                    design[(2 * i, col)] = root * jacobian.x_axis.x * value;
                    design[(2 * i, k + col)] = root * jacobian.y_axis.x * value;
                    design[(2 * i + 1, col)] = root * jacobian.x_axis.y * value;
                    design[(2 * i + 1, k + col)] = root * jacobian.y_axis.y * value;
                }
                rhs[(2 * i, 0)] = root * residual.x;
                rhs[(2 * i + 1, 0)] = root * residual.y;
            }
            let solution = Lstsq::new(design).solve(&rhs)?;
            Some(Coefficients {
                u: (0..k).map(|i| solution[(i, 0)]).collect(),
                v: (0..k).map(|i| solution[(k + i, 0)]).collect(),
            })
        }
    }

    impl SipPolynomial {
        /// The correction `sip` that `transform` warps the pairs best by: the weighted least
        /// squares of `T(r) + J(r)·c(r) − t` in target pixels. Exact for an affine `T`, first order
        /// for a homography. `None` when the pairs do not determine it.
        ///
        /// A conformal `T` has `JᵀJ = s²·I`, so the residual separates exactly into the reference
        /// frame, `c − J⁻¹·(t − T(r))` at weight `w·s²`, and the u and v coefficients solve apart.
        /// Any other `T` couples them through `J`.
        pub(crate) fn fit_under(
            transform: &Transform,
            pairs: SipPairs<'_>,
            sip: SipModel,
        ) -> Option<Self> {
            let system = SipSystem::new(pairs, sip);
            let conformal = matches!(
                transform.transform_type(),
                TransformType::Translation | TransformType::Euclidean | TransformType::Similarity
            );
            let coefficients = if conformal {
                system.conformal(transform)?
            } else {
                system.coupled(transform)?
            };
            Some(Self {
                norm: system.norm,
                order: system.order,
                coeffs_u: coefficients.u,
                coeffs_v: coefficients.v,
            })
        }

        /// The corrected residual of each pair: `|T(r + c(r)) − t|`, in target pixels.
        pub(crate) fn corrected_residuals(
            &self,
            ref_points: &[DVec2],
            target_points: &[DVec2],
            transform: &Transform,
        ) -> Vec<f64> {
            ref_points
                .iter()
                .zip(target_points)
                .map(|(&r, &t)| (transform.apply(self.correct(r)) - t).length())
                .collect()
        }

        /// The largest correction over a grid of `grid_spacing` across `size`, far edges included.
        #[expect(
            clippy::cast_sign_loss,
            reason = "a size over a positive grid spacing is non-negative"
        )]
        pub(crate) fn max_grid_correction(&self, size: USize2, grid_spacing: f64) -> f64 {
            // Integer-stepped so float drift cannot skip the boundary band.
            let nx = (size.width as f64 / grid_spacing).floor() as usize;
            let ny = (size.height as f64 / grid_spacing).floor() as usize;
            let mut max_mag = 0.0f64;
            for iy in 0..=ny {
                for ix in 0..=nx {
                    let point = DVec2::new(ix as f64 * grid_spacing, iy as f64 * grid_spacing);
                    max_mag = max_mag.max(self.correction_at(point).length());
                }
            }
            max_mag
        }
    }
}

#[cfg(test)]
mod tests;
