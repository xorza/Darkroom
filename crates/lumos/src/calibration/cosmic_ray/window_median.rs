//! [`WindowMedian`]: the medians of eight pixels' windows at once.

use std::array;

use common::Buffer2;

use crate::calibration::cosmic_ray::lattice::Lattice;
use crate::math::statistics::float;

/// The pixels one forgetful selection runs over at once: an AVX2 register of `i32`s.
pub(super) const LANES: usize = 8;

/// Eight windows as keys, the values of one place in each beside one another.
pub(super) type WindowLanes = Vec<[i32; LANES]>;

/// The median over a pixel's `(2r+1)²` neighbours on its grid, the border replicated.
///
/// Not star detection's `median_filter::MedianRows`, even for `radius` 1: that one *shrinks* its
/// window at the border. L.A.Cosmic differences two of these windows
/// (`median₃ − median₇(median₃)`), so every radius must share one border convention.
///
/// The eight medians are taken together by forgetful selection ([`median_of_lanes`]) on
/// `total_cmp`'s integer keys, so each is the value `median_mut` picks, NaN and signed zero
/// included.
#[derive(Debug, Clone, Copy)]
pub(super) struct WindowMedian<'a> {
    pub(super) data: &'a Buffer2<f32>,
    pub(super) lattice: Lattice,
    pub(super) radius: isize,
}

impl WindowMedian<'_> {
    /// The medians about the pixels of row `y` at the columns `cols`.
    pub(super) fn at(
        self,
        y: usize,
        cols: &[usize; LANES],
        lanes: &mut WindowLanes,
    ) -> [f32; LANES] {
        let Self {
            data,
            lattice,
            radius,
        } = self;
        lanes.clear();
        for dy in -radius..=radius {
            let row = data.row(lattice.row(y, dy));
            for dx in -radius..=radius {
                lanes.push(array::from_fn(|lane| {
                    float::signed_key(row[lattice.col(cols[lane], dx)])
                }));
            }
        }
        median_of_lanes(lanes)
    }
}

/// Each lane's median of `lanes`, an odd count of them, by forgetful selection (Paeth): keep
/// `k + 2` of the `2k + 1` values, drop the least and the greatest, take the next value, and
/// repeat until three are left, whose middle is the median.
///
/// With `W` the kept values and `U` the unseen ones, `|W| = |U| + 3` throughout. The median of
/// `W ∪ U` has `|U| + 1` values below it, so not all of `W` lies above it, nor all below: `W`'s
/// least is at or below it and `W`'s greatest at or above, and dropping one from each side leaves
/// the median where it was. Each move is a compare-exchange of every lane at once, so the lanes
/// share one branch-free sweep. Overwrites `lanes`.
pub(super) fn median_of_lanes(lanes: &mut [[i32; LANES]]) -> [f32; LANES] {
    let count = lanes.len();
    debug_assert!(count % 2 == 1, "an odd window");
    debug_assert!(count >= 3, "a window of three or more");
    let exchange = |lanes: &mut [[i32; LANES]], low: usize, high: usize| {
        let (a, b) = (lanes[low], lanes[high]);
        lanes[low] = array::from_fn(|lane| a[lane].min(b[lane]));
        lanes[high] = array::from_fn(|lane| a[lane].max(b[lane]));
    };
    let (mut first, mut end, mut next) = (0, count / 2 + 2, count / 2 + 2);
    loop {
        for idx in first + 1..end {
            exchange(lanes, first, idx);
        }
        for idx in first + 1..end - 1 {
            exchange(lanes, idx, end - 1);
        }
        if end - first == 3 {
            debug_assert_eq!(next, count);
            return lanes[first + 1].map(float::from_signed_key);
        }
        first += 1;
        end -= 1;
        lanes[end] = lanes[next];
        end += 1;
        next += 1;
    }
}
