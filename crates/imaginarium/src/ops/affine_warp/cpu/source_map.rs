//! [`SourceMap`]: the input position an output pixel samples.

use glam::{Affine2, Vec2};

/// The output-to-input map of a warp: output pixel `(x, y)`, at its centre `(x + ½, y + ½)`,
/// samples the input at `(a · px + c · py) + tx` across and `(b · px + d · py) + ty` down, each
/// product and sum rounded apart in this order, as glam's `Affine2::transform_point2` takes it.
/// The vector kernels compute the same expressions, and take off the ½ of
/// [`PackedSource::bilinear`](crate::ops::affine_warp::cpu::packed_source::PackedSource::bilinear)
/// after them.
#[derive(Debug, Clone, Copy)]
pub(super) struct SourceMap {
    /// `(a, b)`: the input step of one output pixel across.
    pub(super) x_axis: Vec2,
    /// `(c, d)`: the input step of one output row down.
    pub(super) y_axis: Vec2,
    /// `(tx, ty)`.
    pub(super) translation: Vec2,
}

impl SourceMap {
    pub(super) fn new(inverse: Affine2) -> Self {
        Self {
            x_axis: inverse.matrix2.x_axis,
            y_axis: inverse.matrix2.y_axis,
            translation: inverse.translation,
        }
    }

    #[inline]
    pub(super) fn point(self, x: usize, y: usize) -> Vec2 {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        Vec2::new(
            (self.x_axis.x * px + self.y_axis.x * py) + self.translation.x,
            (self.x_axis.y * px + self.y_axis.y * py) + self.translation.y,
        )
    }
}
