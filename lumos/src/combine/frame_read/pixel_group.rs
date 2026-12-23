//! [`PixelGroup`]: the pixels a combine gathers together.

use std::array;

use crate::combine::reducer::sample_lanes::LANES;

/// One to [`LANES`] pixels of one row of a chunk.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PixelGroup {
    /// The index of the row's first pixel in the chunk's planes.
    row_start: usize,
    /// Where each lies along the row; those past `count` repeat the first.
    xs: [usize; LANES],
    count: usize,
}

impl PixelGroup {
    /// The pixels at `xs` of the row that starts at `row_start`, one to [`LANES`] of them.
    pub(crate) fn new(row_start: usize, xs: &[usize]) -> Self {
        debug_assert!((1..=LANES).contains(&xs.len()));
        Self {
            row_start,
            xs: array::from_fn(|lane| *xs.get(lane).unwrap_or(&xs[0])),
            count: xs.len(),
        }
    }

    /// The pixels of a row `width` wide in order, the last group what is left.
    pub(crate) fn along(row_start: usize, width: usize) -> impl Iterator<Item = Self> {
        (0..width).step_by(LANES).map(move |start| {
            let count = LANES.min(width - start);
            Self {
                row_start,
                xs: array::from_fn(|lane| if lane < count { start + lane } else { start }),
                count,
            }
        })
    }

    pub(crate) const fn count(&self) -> usize {
        self.count
    }

    /// Where each lane's pixel lies along the row, a lane past [`Self::count`] at the first's.
    pub(crate) const fn xs(&self) -> &[usize; LANES] {
        &self.xs
    }

    /// Each lane that holds a pixel, and where the pixel lies along the row.
    pub(crate) fn pixels(&self) -> impl Iterator<Item = (usize, usize)> {
        self.xs[..self.count].iter().copied().enumerate()
    }

    /// The value of each lane's pixel in `plane`, one of the chunk's.
    #[inline(always)]
    pub(crate) fn read<T: Copy>(&self, plane: &[T]) -> [T; LANES] {
        let row = &plane[self.row_start..];
        let first = self.xs[0];
        // Eight different pixels side by side, as a whole row's are but at its end.
        if self.count == LANES && self.xs[LANES - 1] == first + LANES - 1 {
            return *row[first..]
                .first_chunk()
                .expect("the plane holds the row's pixels");
        }
        self.xs.map(|x| row[x])
    }
}

#[cfg(test)]
mod tests {
    use crate::combine::frame_read::pixel_group::PixelGroup;

    /// Over a plane of 0, 1, 2, … a row of 11 from 100 on is a group of eight and one of the three
    /// left, whose other lanes repeat its first; and pixels apart are read where they lie.
    #[test]
    fn a_group_reads_its_pixels() {
        let plane: Vec<usize> = (0..200).collect();
        let groups: Vec<PixelGroup> = PixelGroup::along(100, 11).collect();
        assert_eq!(groups.len(), 2);
        assert_eq!(
            groups[0].read(&plane),
            [100, 101, 102, 103, 104, 105, 106, 107]
        );
        assert_eq!(
            groups[1].read(&plane),
            [108, 109, 110, 108, 108, 108, 108, 108]
        );
        let lanes: Vec<(usize, usize)> = groups[1].pixels().collect();
        assert_eq!(lanes, [(0, 8), (1, 9), (2, 10)]);
        let apart = PixelGroup::new(100, &[2, 3, 5, 7, 11, 13, 17, 19]);
        assert_eq!(apart.read(&plane), [102, 103, 105, 107, 111, 113, 117, 119]);
    }
}
