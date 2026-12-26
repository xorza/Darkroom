//! [`BandScan`]: the input pixels whose drops can reach one band of the output, and the
//! [`Outline`] that bounds them.

use std::iter;
use std::ops::Range;

use glam::{DVec2, USizeVec2};

use common::USize2;

/// Input rows of slack on the strip an outline is cut by: far above the rounding of an outline's
/// vertices (coordinates of 10⁵ pixels carry 10⁻¹¹) and far below a pixel, so a pixel centred
/// exactly on a vertex is not lost to rounding and no column more is scanned.
const STRIP_GUARD: f64 = 1e-6;

/// The region of the input a band's output rectangle comes back onto: its four corners, and how
/// far from the outline, in input pixels, a pixel whose drop reaches inside can lie.
#[derive(Debug, Clone, Copy)]
pub(super) struct Outline {
    pub(super) vertices: [DVec2; 4],
    pub(super) reach: f64,
}

impl Outline {
    fn rows(&self) -> [f64; 2] {
        let [first, last] = self.vertices.iter().fold(
            [f64::INFINITY, f64::NEG_INFINITY],
            |[first, last], vertex| [first.min(vertex.y), last.max(vertex.y)],
        );
        [first - self.reach, last + self.reach]
    }

    /// The input columns of row `row` within reach of the outline, on a frame `width` wide.
    ///
    /// The region's widest point within the strip of rows a drop reaches from `row` lies on the
    /// outline inside the strip, or where the outline crosses its edges: the edges cut to the
    /// strip give the extent, for any outline, convex or not.
    #[expect(
        clippy::cast_sign_loss,
        reason = "each bound is held at 0 or above first, and the cast saturates at the top"
    )]
    fn cols(&self, row: usize, width: usize) -> Range<usize> {
        let low = row as f64 - self.reach - STRIP_GUARD;
        let high = row as f64 + self.reach + STRIP_GUARD;
        let mut extent = [f64::INFINITY, f64::NEG_INFINITY];
        let edges = self
            .vertices
            .iter()
            .zip(self.vertices.iter().cycle().skip(1));
        for (&a, &b) in edges {
            if a.y.max(b.y) < low || a.y.min(b.y) > high {
                continue;
            }
            let [enter, leave] = if a.y == b.y {
                [0.0, 1.0]
            } else {
                let [to_low, to_high] = [low, high].map(|y| (y - a.y) / (b.y - a.y));
                [to_low.min(to_high).max(0.0), to_low.max(to_high).min(1.0)]
            };
            for t in [enter, leave] {
                let x = a.x + t * (b.x - a.x);
                extent = [extent[0].min(x), extent[1].max(x)];
            }
        }
        if extent[0] > extent[1] {
            return 0..0;
        }
        let start = ((extent[0] - self.reach).floor().max(0.0) as usize).min(width);
        let end = ((extent[1] + self.reach).ceil() + 1.0).max(0.0) as usize;
        start..end.min(width).max(start)
    }
}

/// The input pixels whose drops can reach one band of the output: a run of rows, and in each row
/// the columns its outline spans.
#[derive(Debug, Clone)]
pub(super) struct BandScan {
    rows: Range<usize>,
    /// `None` when nothing bounds the band's columns, and every column of a row is scanned.
    outline: Option<Outline>,
    width: usize,
}

impl BandScan {
    /// The scan of a band of a frame of `size` whose output rectangle came back onto the input as
    /// `outline`: every pixel when nothing bounds it.
    #[expect(
        clippy::cast_sign_loss,
        reason = "each bound is held at 0 or above first, and the cast saturates at the top"
    )]
    pub(super) fn new(outline: Option<Outline>, size: USize2) -> Self {
        let USize2 { width, height } = size;
        let Some(outline) = outline else {
            return Self {
                rows: 0..height,
                outline: None,
                width,
            };
        };
        // Saturating float casts: a degenerate inverse (non-finite vertices) yields an empty range.
        let [first, last] = outline.rows();
        let start = (first.floor().max(0.0) as usize).min(height);
        let end = (last.ceil() + 1.0).max(0.0) as usize;
        Self {
            rows: start..end.min(height).max(start),
            outline: Some(outline),
            width,
        }
    }

    pub(super) fn rows(&self) -> Range<usize> {
        self.rows.clone()
    }

    pub(super) fn cols(&self, row: usize) -> Range<usize> {
        match &self.outline {
            Some(outline) => outline.cols(row, self.width),
            None => 0..self.width,
        }
    }

    pub(super) fn contains(&self, pixel: USizeVec2) -> bool {
        self.rows.contains(&pixel.y) && self.cols(pixel.y).contains(&pixel.x)
    }
}

/// The columns of input row `row`, on a frame `width` wide, that none of `scans` reads, a run at a
/// time from the left.
pub(super) fn unscanned_cols(
    scans: &[BandScan],
    row: usize,
    width: usize,
) -> impl Iterator<Item = Range<usize>> + '_ {
    let scanned = move || {
        scans
            .iter()
            .filter(move |scan| scan.rows.contains(&row))
            .map(move |scan| scan.cols(row))
            .filter(|cols| !cols.is_empty())
    };
    let mut from = 0;
    iter::from_fn(move || {
        while let Some(end) = scanned()
            .filter(|cols| cols.contains(&from))
            .map(|cols| cols.end)
            .max()
        {
            from = end;
        }
        let start = from;
        from = scanned()
            .map(|cols| cols.start)
            .filter(|&next| next > start)
            .min()
            .unwrap_or(width);
        (start < from).then_some(start..from)
    })
}

#[cfg(test)]
mod tests {
    use std::iter;

    use common::USize2;
    use glam::DVec2;

    use crate::drizzle::accumulator::band_scan::{BandScan, Outline, unscanned_cols};

    /// In rows 2 to 4 of a 20-wide frame the outlines span columns 3 to 5, 5 to 8 and 14 to 15,
    /// whole numbers, so no slack is added: columns 0 to 2, 9 to 13 and 16 to 19 are left, and row
    /// 8, which no scan reaches, whole.
    #[test]
    fn the_columns_no_scan_reads_are_the_gaps_between_them() {
        let size = USize2::new(20, 10);
        let scans = [[14.0, 15.0], [3.0, 5.0], [5.0, 8.0]].map(|[left, right]| {
            let outline = Outline {
                vertices: [[left, 2.0], [right, 2.0], [right, 4.0], [left, 4.0]].map(DVec2::from),
                reach: 0.0,
            };
            BandScan::new(Some(outline), size)
        });
        let left = |row: usize| unscanned_cols(&scans, row, 20).collect::<Vec<_>>();
        assert_eq!(left(3), [0..3, 9..14, 16..20]);
        assert_eq!(left(8), iter::once(0..20).collect::<Vec<_>>());
        let whole = [BandScan::new(None, size)];
        assert_eq!(unscanned_cols(&whole, 3, 20).count(), 0);
    }
}
