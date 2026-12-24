//! [`RowPoss`]: one output row's source positions, evaluated once for every reader.

use std::ops::Range;

use glam::{DVec2, I64Vec2};

use crate::math::dmat3::DMat3;
use crate::registration::resample::source_pos::SourcePos;
use crate::registration::resample::warp_extent::{WarpExtent, WarpSizes};
use crate::registration::transform::TransformType;
use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::inverse_warp::InverseWarp;

/// The source position of every pixel of one output row, evaluated once and read by every channel
/// and the quality maps.
///
/// A row of a model without SIP is affine in `x` in its numerators and, for a homography, its
/// denominator, so the row's `y` terms are taken once and each pixel adds its `x` terms. The
/// arithmetic is [`WarpTransform::apply`]'s, operation for operation, so the positions are the
/// same bits. A SIP correction is a polynomial in `x` alone along one row
/// ([`SipPolynomial::row`](crate::registration::distortion::sip::SipPolynomial::row)).
#[derive(Debug, Default)]
pub(super) struct RowPoss {
    poss: Vec<Option<SourcePos>>,
}

impl RowPoss {
    /// Fill with the positions row `y` of the output of `extent` samples in its source.
    pub(super) fn fill(&mut self, y: usize, transform: &WarpTransform, extent: &WarpExtent) {
        let WarpExtent {
            sizes: WarpSizes { source, output },
            columns,
            rows,
        } = extent;
        let source = *source;
        let width = output.width;
        self.poss.clear();
        self.poss.reserve_exact(width);
        let I64Vec2 { x: left, y: top } = transform.origin().as_i64vec2();
        let y_on_reference = (y as i64 + top) as f64;
        if let Some(sip) = transform.sip() {
            if rows.contains(&y) {
                let row = sip.row(y_on_reference);
                self.poss.resize(columns.start, None);
                self.poss.extend(
                    on_reference(columns.clone(), left).map(|x| {
                        SourcePos::within(transform.linear().apply(row.correct(x)), source)
                    }),
                );
            }
            self.poss.resize(width, None);
            return;
        }
        let y = y_on_reference;
        let linear = transform.linear();
        let m = linear.matrix();
        let (by, ey) = (m[1] * y, m[4] * y);
        if linear.transform_type() == TransformType::Homography {
            let hy = m[7] * y;
            self.poss.extend(on_reference(0..width, left).map(|x| {
                let w = m[6] * x + hy + m[8];
                // `DMat3::transform_point`'s horizon: a point on or past it maps outside.
                if !DMat3::maps_forward(w) {
                    return None;
                }
                let p = DVec2::new((m[0] * x + by + m[2]) / w, (m[3] * x + ey + m[5]) / w);
                SourcePos::within(p, source)
            }));
        } else {
            // `w` is 1 exactly, and dividing by 1 is the identity, so it is left out.
            self.poss.extend(on_reference(0..width, left).map(|x| {
                SourcePos::within(
                    DVec2::new(m[0] * x + by + m[2], m[3] * x + ey + m[5]),
                    source,
                )
            }));
        }
    }

    /// Fill with where row `y` of the output of `sizes` lies on its source, which `inverse` takes
    /// it to.
    pub(super) fn fill_inverse(&mut self, y: usize, inverse: &InverseWarp, sizes: WarpSizes) {
        let WarpSizes { source, output } = sizes;
        self.poss.clear();
        self.poss.extend((0..output.width).map(|x| {
            let p = inverse.pos(DVec2::new(x as f64, y as f64))?;
            SourcePos::within(p, source)
        }));
    }

    pub(super) fn poss(&self) -> &[Option<SourcePos>] {
        &self.poss
    }
}

/// `columns` of an output whose first is `left` of the reference, there: counted in integers, so
/// the origin costs a pixel nothing.
#[expect(
    clippy::cast_possible_wrap,
    reason = "an image's columns are far below i64::MAX"
)]
fn on_reference(columns: Range<usize>, left: i64) -> impl ExactSizeIterator<Item = f64> {
    let first = columns.start as i64 + left;
    (0..columns.len()).map(move |x| (first + x as i64) as f64)
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
