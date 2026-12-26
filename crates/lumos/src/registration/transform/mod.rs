//! Transformation matrix for image registration.

pub(crate) mod linear_model;
pub(crate) mod local_geometry;

use common::Libm;
use std::fmt;
use std::fmt::{Display, Formatter};

use glam::{DMat2, DVec2};

use crate::math::dmat3::DMat3;
use crate::registration::transform::local_geometry::LocalGeometry;

const UNIT_ROUNDOFF: f64 = f64::EPSILON / 2.0;
/// The largest coordinate magnitude a transform is asked to map, in pixels: 2²⁰.
const COORDINATE_RANGE: f64 = 1_048_576.0;
/// How far normalizing a matrix may move a mapped point, in pixels.
const NORMALIZATION_TOLERANCE_PX: f64 = 1e-3;
/// The smallest `|m[8]|`, relative to the largest entry `M`, that a matrix is normalized from.
///
/// `m[8]` has absolute rounding error of order `u·M` (`u` the unit roundoff), so dividing by it
/// moves a mapped point by about `u·(M/|m[8]|)·|T(p)|`. Holding that to
/// [`NORMALIZATION_TOLERANCE_PX`] for `|T(p)|` up to [`COORDINATE_RANGE`] needs
/// `|m[8]|/M ≥ u·COORDINATE_RANGE/tolerance`, about 1.2e-7.
const MIN_HOMOGENEOUS_SCALE: f64 = UNIT_ROUNDOFF * COORDINATE_RANGE / NORMALIZATION_TOLERANCE_PX;

/// A concrete transformation model, in increasing degrees of freedom.
///
/// Ordered by complexity, which [`Transform::compose`] uses to pick the more general of two.
/// No `Default`: nothing asks for "the" model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TransformType {
    /// Translation only (2 DOF: dx, dy)
    Translation,
    /// Translation + Rotation (3 DOF: dx, dy, angle)
    Euclidean,
    /// Translation + Rotation + Uniform Scale (4 DOF)
    Similarity,
    /// Full affine (6 DOF: handles differential scaling and shear)
    Affine,
    /// Projective/Homography (8 DOF: handles perspective)
    Homography,
}

impl TransformType {
    /// The transform's free parameters.
    pub const fn parameter_count(self) -> usize {
        match self {
            Self::Translation => 2,
            Self::Euclidean => 3,
            Self::Similarity => 4,
            Self::Affine => 6,
            Self::Homography => 8,
        }
    }

    /// Minimum number of point correspondences required to estimate this transform.
    pub const fn min_points(self) -> usize {
        self.parameter_count().div_ceil(2)
    }
}

/// 3x3 homogeneous transformation matrix.
///
/// Coefficients are exposed in row-major order:
/// ```text
/// | a  b  tx |   | m[0] m[1] m[2] |
/// | c  d  ty | = | m[3] m[4] m[5] |
/// | g  h  1  |   | m[6] m[7] m[8] |
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Transform {
    matrix: DMat3,
    transform_type: TransformType,
}

impl Default for Transform {
    fn default() -> Self {
        Self::identity()
    }
}

impl Display for Transform {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let t = self.translation_components();
        // At the origin, where a homography's own matrix entries act.
        let geometry = self.local_geometry(DVec2::ZERO);
        let rotation_deg = geometry.rotation.to_degrees();
        let [major, minor] = geometry.stretch;

        // Each model shows only the components it constrains.
        match self.transform_type {
            TransformType::Translation => {
                write!(f, "Translation(dx={:.2}, dy={:.2})", t.x, t.y)
            }
            TransformType::Euclidean => {
                write!(
                    f,
                    "Euclidean(dx={:.2}, dy={:.2}, rot={:.3}°)",
                    t.x, t.y, rotation_deg
                )
            }
            TransformType::Similarity => write!(
                f,
                "Similarity(dx={:.2}, dy={:.2}, rot={:.3}°, scale={:.4})",
                t.x, t.y, rotation_deg, major
            ),
            model => write!(
                f,
                "{model:?}(dx={:.2}, dy={:.2}, rot={:.3}°, stretch={:.4}/{:.4})",
                t.x, t.y, rotation_deg, major, minor
            ),
        }
    }
}

impl Transform {
    pub const fn identity() -> Self {
        Self {
            matrix: DMat3::identity(),
            transform_type: TransformType::Translation,
        }
    }

    pub const fn translation(t: DVec2) -> Self {
        Self {
            matrix: DMat3::from_array([1.0, 0.0, t.x, 0.0, 1.0, t.y, 0.0, 0.0, 1.0]),
            transform_type: TransformType::Translation,
        }
    }

    pub fn euclidean(t: DVec2, angle: f64) -> Self {
        let cos_a = angle.libm_cos();
        let sin_a = angle.libm_sin();
        Self {
            matrix: DMat3::from_array([cos_a, -sin_a, t.x, sin_a, cos_a, t.y, 0.0, 0.0, 1.0]),
            transform_type: TransformType::Euclidean,
        }
    }

    pub fn similarity(t: DVec2, angle: f64, scale: f64) -> Self {
        let cos_a = angle.libm_cos() * scale;
        let sin_a = angle.libm_sin() * scale;
        Self {
            matrix: DMat3::from_array([cos_a, -sin_a, t.x, sin_a, cos_a, t.y, 0.0, 0.0, 1.0]),
            transform_type: TransformType::Similarity,
        }
    }

    pub const fn affine(params: [f64; 6]) -> Self {
        Self {
            matrix: DMat3::from_array([
                params[0], params[1], params[2], params[3], params[4], params[5], 0.0, 0.0, 1.0,
            ]),
            transform_type: TransformType::Affine,
        }
    }

    pub const fn homography(params: [f64; 8]) -> Self {
        Self {
            matrix: DMat3::from_array([
                params[0], params[1], params[2], params[3], params[4], params[5], params[6],
                params[7], 1.0,
            ]),
            transform_type: TransformType::Homography,
        }
    }

    pub const fn scale(s: DVec2) -> Self {
        Self {
            matrix: DMat3::from_array([s.x, 0.0, 0.0, 0.0, s.y, 0.0, 0.0, 0.0, 1.0]),
            transform_type: TransformType::Affine,
        }
    }

    /// Bring `matrix` to `m[8] = 1`; `None` when that division would cost more precision than
    /// [`MIN_HOMOGENEOUS_SCALE`] allows, or an entry is not finite.
    ///
    /// A model below [`TransformType::Homography`] is built with `m[6] = m[7] = 0`, and its
    /// products and inverses keep those exact zeros.
    fn from_matrix(matrix: DMat3, transform_type: TransformType) -> Option<Self> {
        let entries = matrix.as_array();
        if !entries.iter().all(|value| value.is_finite()) {
            return None;
        }
        let largest = entries
            .iter()
            .fold(0.0f64, |acc, value| acc.max(value.abs()));
        let scale = entries[8];
        if scale == 0.0 || scale.abs() < MIN_HOMOGENEOUS_SCALE * largest {
            return None;
        }
        let matrix = DMat3::from_array(entries.map(|value| value / scale));
        debug_assert!(
            transform_type == TransformType::Homography || (matrix[6] == 0.0 && matrix[7] == 0.0),
            "a {transform_type:?} transform has no perspective row, got [{}, {}]",
            matrix[6],
            matrix[7]
        );
        Some(Self {
            matrix,
            transform_type,
        })
    }

    /// A homography from a matrix of arbitrary homogeneous scale, such as a DLT solve's null
    /// vector; `None` when [`Self::from_matrix`] cannot normalize it.
    pub(super) fn from_homography_matrix(matrix: DMat3) -> Option<Self> {
        Self::from_matrix(matrix, TransformType::Homography)
    }

    pub const fn matrix(&self) -> &[f64; 9] {
        self.matrix.as_array()
    }

    pub const fn transform_type(&self) -> TransformType {
        self.transform_type
    }

    /// Maps a point from reference coordinates to target coordinates.
    ///
    /// `T.inverse().apply` maps back. Aligning a target image samples it at the target point each
    /// reference pixel maps to; [`WarpConfig::warp`](crate::WarpConfig::warp) does this.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use glam::DVec2;
    /// use lumos::{Registrar, RegistrationConfig, Star};
    ///
    /// # fn example(ref_stars: &[Star], target_stars: &[Star], ref_pos: DVec2)
    /// # -> Result<(), Box<dyn std::error::Error>> {
    /// let result = Registrar::new(RegistrationConfig::default()).register(ref_stars, target_stars)?;
    /// let transform = result.warp().linear();
    ///
    /// let target_pos = transform.apply(ref_pos);
    ///
    /// let round_tripped = transform.inverse().apply(target_pos);
    /// # Ok(())
    /// # }
    /// ```
    pub const fn apply(&self, p: DVec2) -> DVec2 {
        self.matrix.transform_point(p)
    }

    /// The inverse transform, or `None` when the matrix is singular or, for a homography, its
    /// inverse cannot be normalized; holds exactly when [`Self::is_valid`] does.
    #[must_use]
    pub fn try_inverse(&self) -> Option<Self> {
        Self::from_matrix(self.matrix.inverse()?, self.transform_type)
    }

    /// The inverse transform.
    ///
    /// # Panics
    /// When [`Self::try_inverse`] is `None`: the matrix is singular, or the inverse of a
    /// homography cannot be normalized.
    #[must_use]
    pub fn inverse(&self) -> Self {
        self.try_inverse()
            .expect("the transform is singular, or its inverse cannot be normalized")
    }

    /// Compose two transforms: `self · other`, which applies `other` first. The result is the more
    /// general of the two models.
    ///
    /// # Panics
    /// When the product is a homography that sends the origin too far out to be normalized.
    #[must_use]
    pub fn compose(&self, other: &Self) -> Self {
        self.try_compose(other)
            .expect("the product of two transforms cannot be normalized")
    }

    /// [`Self::compose`], or `None` when the product cannot be normalized.
    pub fn try_compose(&self, other: &Self) -> Option<Self> {
        let transform_type = self.transform_type.max(other.transform_type);
        Self::from_matrix(self.matrix.mul_mat(&other.matrix), transform_type)
    }

    /// The Jacobian of [`Self::apply`] at `p`, its columns the images of the x and y steps.
    ///
    /// With `T(p) = (u, v) / w`, `u = a·x + b·y + c`, `v = d·x + e·y + f` and `w = g·x + h·y + 1`,
    /// it is `[[a − X·g, b − X·h], [d − Y·g, e − Y·h]] / w` at `(X, Y) = T(p)`.
    pub fn jacobian(&self, p: DVec2) -> DMat2 {
        let m = self.matrix.as_array();
        let w = m[6] * p.x + m[7] * p.y + m[8];
        let image = self.apply(p);
        DMat2::from_cols(
            DVec2::new(m[0] - image.x * m[6], m[3] - image.y * m[6]) / w,
            DVec2::new(m[1] - image.x * m[7], m[4] - image.y * m[7]) / w,
        )
    }

    pub fn translation_components(&self) -> DVec2 {
        DVec2::new(self.matrix[2], self.matrix[5])
    }

    /// The rotation and stretch of the Jacobian at `p`; one value everywhere below a homography.
    pub fn local_geometry(&self, p: DVec2) -> LocalGeometry {
        LocalGeometry::of(self.jacobian(p))
    }

    /// Whether `p` maps to a real image: on the side of a homography's horizon the origin is on
    /// ([`DMat3::maps_forward`]). Every model below a homography maps every point.
    pub(crate) const fn maps_forward(&self, p: DVec2) -> bool {
        DMat3::maps_forward(self.matrix.weight_at(p))
    }

    /// Whether this is a usable transformation: every entry finite, and an inverse that
    /// [`Self::try_inverse`] can represent.
    pub fn is_valid(&self) -> bool {
        self.try_inverse().is_some()
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use common::Libm as _;
    use glam::DVec2;

    use crate::math::dmat3::DMat3;
    use crate::registration::transform::{Transform, TransformType};

    impl Transform {
        pub fn rotation_around(center: DVec2, angle: f64) -> Self {
            let cos_a = angle.libm_cos();
            let sin_a = angle.libm_sin();
            let tx = center.x - cos_a * center.x + sin_a * center.y;
            let ty = center.y - sin_a * center.x - cos_a * center.y;
            Self {
                matrix: DMat3::from_array([cos_a, -sin_a, tx, sin_a, cos_a, ty, 0.0, 0.0, 1.0]),
                transform_type: TransformType::Euclidean,
            }
        }
    }
}

#[cfg(test)]
mod tests;
