//! [`WarpFootprint`]: the part of a warp's output its source covers.

use common::USize2;
use glam::DVec2;

use crate::registration::warp_transform::WarpTransform;

/// Source pixels between two points of a border taken back to the output.
///
/// A SIP edge bends off the chord between two points by at most `stride²/8·|∂²W|`: under 0.01 px
/// for a lens that moves the corners of a 6000 px frame by 20 px, whose second derivative is some
/// 1e-5 a pixel.
const BORDER_STRIDE: usize = 64;

/// The border of a source, half a pixel beyond its outer centres, as a closed polygon on the
/// output. An output pixel samples the source exactly where its centre lies inside.
#[derive(Debug)]
pub(crate) struct WarpFootprint {
    vertices: Vec<DVec2>,
}

/// The columns, from the first through the last, one row of the output takes from a source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RowSpan {
    pub(crate) row: i64,
    pub(crate) first: i64,
    pub(crate) last: i64,
}

impl WarpFootprint {
    /// Where the source of `size` that `warp` samples lies on its output. A border point past the
    /// map's horizon, or where its correction has no inverse, is left out.
    pub(crate) fn of(warp: &WarpTransform, size: USize2) -> Self {
        let inverse = warp.inverse();
        let USize2 { width, height } = size;
        let last = DVec2::new(width as f64, height as f64) - 0.5;
        let along = |length: usize| (0..length).step_by(BORDER_STRIDE).map(|at| at as f64);
        let top = along(width).map(|x| DVec2::new(x - 0.5, -0.5));
        let right = along(height).map(|y| DVec2::new(last.x, y - 0.5));
        let bottom = along(width).map(|x| DVec2::new(last.x - x, last.y));
        let left = along(height).map(|y| DVec2::new(-0.5, last.y - y));
        Self {
            vertices: top
                .chain(right)
                .chain(bottom)
                .chain(left)
                .filter_map(|border| inverse.pos(border))
                .filter(|&p| p.is_finite() && warp.maps_forward(p))
                .collect(),
        }
    }

    /// The least and the greatest corner of the box around it; `None` where no border point has a
    /// place on the output.
    pub(crate) fn bounds(&self) -> Option<[DVec2; 2]> {
        self.vertices
            .iter()
            .map(|&vertex| [vertex, vertex])
            .reduce(|[low, high], [vertex, _]| [low.min(vertex), high.max(vertex)])
    }

    /// The pixels each row takes, in ascending rows, a row with none left out: the longest run of
    /// a row whose border bends across it more than twice.
    pub(crate) fn rows(&self) -> Vec<RowSpan> {
        let mut crossings: Vec<(i64, f64)> = Vec::new();
        let next = self.vertices.iter().cycle().skip(1);
        for (&a, &b) in self.vertices.iter().zip(next) {
            let (low, high) = if a.y <= b.y { (a, b) } else { (b, a) };
            // A row belongs to the edge whose lower end it is, so each is crossed an even number of
            // times.
            let rows = low.y.ceil() as i64..high.y.ceil() as i64;
            crossings.extend(rows.map(|row| {
                let along = (row as f64 - low.y) / (high.y - low.y);
                (row, low.x + along * (high.x - low.x))
            }));
        }
        crossings.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        crossings
            .chunk_by(|a, b| a.0 == b.0)
            .filter_map(|row| {
                let (pairs, _) = row.as_chunks::<2>();
                pairs
                    .iter()
                    .map(|&[(row, first), (_, last)]| RowSpan {
                        row,
                        first: first.ceil() as i64,
                        last: last.floor() as i64,
                    })
                    .filter(|span| span.first <= span.last)
                    .max_by_key(|span| span.last - span.first)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_4;
    use std::ops::Range;

    use common::USize2;
    use glam::{DVec2, IVec2};

    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;
    use crate::registration::warp_transform::warp_footprint::{RowSpan, WarpFootprint};

    const SIZE: USize2 = USize2::new(100, 80);

    /// A light that samples `p + (10, −6)` covers x from −10.5 to 89.5 and y from 5.5 to 85.5 of
    /// the reference: columns −10 to 89 of rows 6 to 85. On an output that starts at (−10, 6) those
    /// are columns 0 to 99 of rows 0 to 79.
    #[test]
    fn a_shifted_light_covers_its_own_size() {
        let warp = WarpTransform::from(Transform::translation(DVec2::new(10.0, -6.0)));
        let rows = |warp: &WarpTransform| WarpFootprint::of(warp, SIZE).rows();
        let spans = |rows: Range<i64>, first| -> Vec<RowSpan> {
            rows.map(|row| RowSpan {
                row,
                first,
                last: first + 99,
            })
            .collect()
        };
        assert_eq!(rows(&warp), spans(6..86, -10));
        assert_eq!(
            WarpFootprint::of(&warp, SIZE).bounds(),
            Some([DVec2::new(-10.5, 5.5), DVec2::new(89.5, 85.5)])
        );
        assert_eq!(rows(&warp.onto(IVec2::new(-10, 6))), spans(0..80, 0));
    }

    /// A quarter turn about the origin puts source (x, y) at (y, −x): columns 0 to 79 of rows −99
    /// to 0. An eighth of a turn makes a diamond, whose rows each hold every pixel the map puts
    /// inside the source and no other.
    #[test]
    fn a_turned_light_covers_what_its_map_puts_inside() {
        let quarter = WarpTransform::from(Transform::affine([0.0, -1.0, 0.0, 1.0, 0.0, 0.0]));
        let rows = WarpFootprint::of(&quarter, SIZE).rows();
        assert_eq!(rows.len(), 100);
        for (span, row) in rows.iter().zip(-99..) {
            assert_eq!(
                *span,
                RowSpan {
                    row,
                    first: 0,
                    last: 79
                }
            );
        }

        let turned =
            WarpTransform::from(Transform::similarity(DVec2::new(3.3, -1.7), FRAC_PI_4, 1.0));
        let inside = |x: i64, y: i64| {
            let p = turned.apply(DVec2::new(x as f64, y as f64));
            (-0.5..99.5).contains(&p.x) && (-0.5..79.5).contains(&p.y)
        };
        let expected: Vec<RowSpan> = (-150..150)
            .filter_map(|row| {
                let mut cols = (-150..150).filter(|&x| inside(x, row));
                let first = cols.next()?;
                Some(RowSpan {
                    row,
                    first,
                    last: cols.next_back().unwrap_or(first),
                })
            })
            .collect();
        assert_eq!(WarpFootprint::of(&turned, SIZE).rows(), expected);
    }
}
