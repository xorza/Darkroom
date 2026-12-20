//! [`Dlt`]: the direct linear transform, a homography's algebraic solution.

use glam::DVec2;
use nalgebra::{DMatrix, Dim, Matrix, RawStorageMut, SMatrix, SVD};

use crate::math::dmat3::DMat3;
use crate::math::lstsq::{self, Lstsq};
use crate::registration::estimate::{Pair, Pairs};
use crate::registration::point_normalization::PointNormalization;
use crate::registration::transform::Transform;

/// The direct linear transform of a set of pairs: the homography `h` whose rows satisfy
/// `A·h = 0` best in the weighted algebraic sense, solved on Hartley-normalized coordinates.
///
/// Degenerate when the system's null space is more than one line (its rank under [`Lstsq`]'s
/// cutoff is below 8) or the denormalized matrix is not an invertible homography: four pairs,
/// three on one line, leave a two-dimensional null space whose every vector would be an arbitrary
/// homography (Hartley & Zisserman, *Multiple View Geometry*, ch. 4). Points nearly degenerate
/// give a matrix the RANSAC plausibility gate and the final fit's reprojection error judge.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dlt {
    pub(crate) reference: PointNormalization,
    pub(crate) target: PointNormalization,
}

impl Dlt {
    pub(crate) fn of(pairs: Pairs<'_>) -> Self {
        Self {
            reference: PointNormalization::hartley(pairs.reference),
            target: PointNormalization::hartley(pairs.target),
        }
    }

    /// The unit-norm null vector of the system each pair adds two rows to, each scaled by `√wᵢ`, in
    /// normalized coordinates; `None` when the system's rank is below 8. A minimal set fills a
    /// fixed 9 × 9 matrix, its last row zero, and allocates nothing; more pairs keep the whole
    /// rectangular system, which [`Lstsq`] reduces by a QR before its SVD, conditioning as `κ`
    /// where the normal equations `AᵀA` would as `κ²`.
    pub(crate) fn solve(self, pairs: Pairs<'_>) -> Option<DMat3> {
        if pairs.len() * 2 <= 9 {
            let mut design = SMatrix::<f64, 9, 9>::zeros();
            self.fill(&mut design, pairs);
            let svd = SVD::new(design, false, true);
            let values = &svd.singular_values;
            let tolerance = lstsq::rank_tolerance(9, 9, values.max());
            if values.iter().filter(|&&value| value > tolerance).count() < 8 {
                return None;
            }
            Some(null_vector(svd.v_t?.row(values.argmin().0).iter()))
        } else {
            let mut design = DMatrix::<f64>::zeros(2 * pairs.len(), 9);
            self.fill(&mut design, pairs);
            Some(null_vector(Lstsq::new(design).null_vector()?.iter()))
        }
    }

    /// `h`, solved in normalized coordinates, as a homography of the pairs' own:
    /// `H = D_target · h · N_reference`. The null vector has no particular last entry, so the
    /// product is normalized once, at the end.
    pub(crate) fn denormalize(self, h: DMat3) -> Option<Transform> {
        let denormalized = DMat3::from_array(*self.target.denormalizing_transform().matrix())
            .mul_mat(&h)
            .mul_mat(&DMat3::from_array(
                *self.reference.normalizing_transform().matrix(),
            ));
        Transform::from_homography_matrix(denormalized).filter(Transform::is_valid)
    }

    /// The rows of the DLT system, two a pair, each scaled by `√wᵢ`:
    /// `[−x −y −1 0 0 0 x·x′ y·x′ x′]` and `[0 0 0 −x −y −1 x·y′ y·y′ y′]`.
    fn fill<R: Dim, C: Dim, S: RawStorageMut<f64, R, C>>(
        self,
        design: &mut Matrix<f64, R, C, S>,
        pairs: Pairs<'_>,
    ) {
        for (
            i,
            Pair {
                reference,
                target,
                weight,
            },
        ) in pairs.iter().enumerate()
        {
            let root = weight.sqrt();
            let DVec2 { x, y } = self.reference.normalize(reference);
            let t = self.target.normalize(target);
            let rows = [
                [-x, -y, -1.0, 0.0, 0.0, 0.0, x * t.x, y * t.x, t.x],
                [0.0, 0.0, 0.0, -x, -y, -1.0, x * t.y, y * t.y, t.y],
            ];
            for (offset, row) in rows.iter().enumerate() {
                for (col, &value) in row.iter().enumerate() {
                    design[(2 * i + offset, col)] = root * value;
                }
            }
        }
    }
}

fn null_vector<'a>(row: impl Iterator<Item = &'a f64>) -> DMat3 {
    let mut data = [0.0; 9];
    for (entry, &value) in data.iter_mut().zip(row) {
        *entry = value;
    }
    DMat3::from_array(data)
}
