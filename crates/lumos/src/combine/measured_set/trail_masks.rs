//! [`TrailMasks`]: which samples of a set lie on a trail.

use std::ops::Range;

use common::{CancelToken, Libm, USize2};
use glam::USizeVec2;

use crate::bit_buffer2::BitBuffer2;
use crate::combine::stack_config::trail_growth::TrailGrowth;
use crate::star_detection::labeling::LabelRun;
use crate::star_detection::labeling::labeler::Labeler;
use crate::star_detection::star_detection_config::extraction_config::Connectivity;

/// How many times longer than wide a trail is at the least.
const MIN_ELONGATION: f64 = 5.0;

/// A bit for each pixel of each frame: first the samples a rejection cut above its band, in any
/// channel, then, by [`Self::grow`], the samples that lie on a trail.
///
/// A row holds every frame's words side by side, so the task that reduces the row has them alone.
#[derive(Debug)]
pub(crate) struct TrailMasks {
    size: USize2,
    frame_count: usize,
    words: Vec<u64>,
}

/// One row of [`TrailMasks`] as its task marks it.
#[derive(Debug)]
pub(super) struct TrailRow<'a> {
    words: &'a mut [u64],
    words_per_frame: usize,
}

/// The masks one frame's trails are found in.
#[derive(Debug)]
struct GrowScratch {
    /// The frame's cut samples.
    cut: BitBuffer2,
    /// Those with the pixels beside them, so a gap of two pixels does not end a trail.
    closed: BitBuffer2,
    trails: BitBuffer2,
    dilation: BitBuffer2,
    labeler: Labeler,
}

impl TrailMasks {
    /// The bytes the marks of `frame_count` frames of `size` hold.
    pub(crate) const fn marks_bytes(size: USize2, frame_count: usize) -> usize {
        words_per_row(size)
            .saturating_mul(size_of::<u64>())
            .saturating_mul(size.height)
            .saturating_mul(frame_count)
    }

    /// The bytes the marks hold with what [`Self::grow`] finds their trails in, but for the
    /// labels, which are few.
    pub(crate) const fn heap_bytes(size: USize2, frame_count: usize) -> usize {
        Self::marks_bytes(size, frame_count).saturating_add(4 * BitBuffer2::heap_bytes(size))
    }

    /// No sample marked.
    pub(super) fn new(size: USize2, frame_count: usize) -> Self {
        Self {
            size,
            frame_count,
            words: vec![0; words_per_row(size) * size.height * frame_count],
        }
    }

    /// Each of `rows`, to mark.
    pub(super) fn rows_mut(&mut self, rows: Range<usize>) -> impl Iterator<Item = TrailRow<'_>> {
        let words_per_frame = words_per_row(self.size);
        let words_per_row = words_per_frame * self.frame_count;
        self.words[rows.start * words_per_row..rows.end * words_per_row]
            .chunks_mut(words_per_row)
            .map(move |words| TrailRow {
                words,
                words_per_frame,
            })
    }

    /// Whether any sample of `rows` is marked.
    pub(super) fn touches(&self, rows: Range<usize>) -> bool {
        let words_per_row = words_per_row(self.size) * self.frame_count;
        self.words[rows.start * words_per_row..rows.end * words_per_row]
            .iter()
            .any(|&word| word != 0)
    }

    /// Whether `frame`'s sample at each of `xs` of row `y` is marked.
    #[inline]
    pub(crate) fn marked<const N: usize>(
        &self,
        frame: usize,
        y: usize,
        xs: &[usize; N],
    ) -> [bool; N] {
        let words = &self.words[self.frame_row(frame, y)];
        xs.map(|x| (words[x / 64] >> (x % 64)) & 1 == 1)
    }

    /// Leave marked what lies within `growth` of a trail among each frame's marked samples, and
    /// nothing else. Stops between frames once `cancel` is set, the marks then half grown.
    pub(super) fn grow(&mut self, growth: TrailGrowth, cancel: &CancelToken) {
        let new_mask = || BitBuffer2::new_default(self.size);
        let mut scratch = GrowScratch {
            cut: new_mask(),
            closed: new_mask(),
            trails: new_mask(),
            dilation: new_mask(),
            labeler: Labeler::default(),
        };
        let words_per_frame = words_per_row(self.size);
        for frame in 0..self.frame_count {
            if cancel.is_cancelled() {
                return;
            }
            for y in 0..self.size.height {
                scratch.cut.row_words_mut(y)[..words_per_frame]
                    .copy_from_slice(&self.words[self.frame_row(frame, y)]);
            }
            scratch.grow(growth);
            for y in 0..self.size.height {
                let row = self.frame_row(frame, y);
                self.words[row].copy_from_slice(&scratch.trails.row_words(y)[..words_per_frame]);
            }
        }
    }

    /// Where `frame`'s words of row `y` lie.
    const fn frame_row(&self, frame: usize, y: usize) -> Range<usize> {
        let words_per_frame = words_per_row(self.size);
        let start = (y * self.frame_count + frame) * words_per_frame;
        start..start + words_per_frame
    }
}

impl TrailRow<'_> {
    /// Mark `frame`'s sample at `x`.
    pub(super) const fn mark(&mut self, frame: usize, x: usize) {
        self.words[frame * self.words_per_frame + x / 64] |= 1 << (x % 64);
    }
}

impl GrowScratch {
    /// Into `trails`, what lies within `growth` of a trail of `cut`.
    fn grow(&mut self, growth: TrailGrowth) {
        let Self {
            cut,
            closed,
            trails,
            dilation,
            labeler,
        } = self;
        closed.clone_from(cut);
        closed.dilate(1, dilation);
        trails.fill(false);
        let map = labeler.label(closed, Connectivity::Eight);
        for component in map.components() {
            let runs = map.runs_of(component.label);
            let extent = Extent::of(cut_samples(cut, runs));
            if extent.length >= f64::from(growth.min_length_px)
                && extent.length >= MIN_ELONGATION * extent.width
            {
                for pos in cut_samples(cut, runs) {
                    trails.set_at(pos, true);
                }
            }
        }
        trails.dilate(growth.grow_px as usize, dilation);
    }
}

/// The set pixels of `cut` along `runs`.
fn cut_samples(cut: &BitBuffer2, runs: &[LabelRun]) -> impl Iterator<Item = USizeVec2> {
    runs.iter().flat_map(move |run| {
        (run.start..run.end)
            .map(|x| USizeVec2::new(x as usize, run.y as usize))
            .filter(|&pos| cut.get_at(pos))
    })
}

/// The sides of the rectangle with a set of pixels' second moments: its own for a solid rectangle,
/// whichever way it lies.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Extent {
    length: f64,
    width: f64,
}

impl Extent {
    /// The extent of the pixels at `poss`, one at least. The moments are summed about the first, so
    /// a far corner of the image loses no digits.
    fn of(mut poss: impl Iterator<Item = USizeVec2>) -> Self {
        let origin = poss
            .next()
            .expect("a component holds a cut sample")
            .as_dvec2();
        let (mut count, mut x, mut y) = (1.0f64, 0.0f64, 0.0f64);
        let (mut xx, mut xy, mut yy) = (0.0f64, 0.0f64, 0.0f64);
        for pos in poss {
            let offset = pos.as_dvec2() - origin;
            count += 1.0;
            x += offset.x;
            y += offset.y;
            xx += offset.x * offset.x;
            xy += offset.x * offset.y;
            yy += offset.y * offset.y;
        }
        // A pixel is a square and not a point, 1/12 of variance along either axis.
        let xx = (xx - x * x / count) / count + 1.0 / 12.0;
        let yy = (yy - y * y / count) / count + 1.0 / 12.0;
        let xy = (xy - x * y / count) / count;
        let middle = f64::midpoint(xx, yy);
        let half_spread = ((xx - yy) / 2.0).libm_hypot(xy);
        Self {
            length: (12.0 * (middle + half_spread)).sqrt(),
            width: (12.0 * (middle - half_spread)).max(0.0).sqrt(),
        }
    }
}

/// The words a frame's row takes.
const fn words_per_row(size: USize2) -> usize {
    size.width.div_ceil(64)
}

#[cfg(test)]
mod test_internals {
    use common::USize2;
    use glam::USizeVec2;

    use crate::combine::measured_set::trail_masks::TrailMasks;

    impl TrailMasks {
        /// The samples at `frames` marked, those of each frame.
        pub(crate) fn of_marks(size: USize2, frames: &[&[USizeVec2]]) -> Self {
            let mut masks = Self::new(size, frames.len());
            for (frame, poss) in frames.iter().enumerate() {
                for pos in *poss {
                    let mut rows = masks.rows_mut(pos.y..pos.y + 1);
                    rows.next().unwrap().mark(frame, pos.x);
                }
            }
            masks
        }
    }
}

#[cfg(test)]
mod tests {
    use common::{CancelToken, USize2};
    use glam::USizeVec2;

    use crate::combine::measured_set::trail_masks::{Extent, TrailMasks};
    use crate::combine::stack_config::trail_growth::TrailGrowth;

    const SIZE: USize2 = USize2::new(150, 100);

    /// The pixels of `masks`' `frame` that are marked.
    fn marked(masks: &TrailMasks, frame: usize) -> Vec<(usize, usize)> {
        (0..SIZE.height)
            .flat_map(|y| (0..SIZE.width).map(move |x| (x, y)))
            .filter(|&(x, y)| masks.marked(frame, y, &[x]) == [true])
            .collect()
    }

    /// `frames`, the marked pixels of each, grown by `growth`.
    fn grown(growth: TrailGrowth, frames: &[Vec<USizeVec2>]) -> TrailMasks {
        let frames: Vec<&[USizeVec2]> = frames.iter().map(Vec::as_slice).collect();
        let mut masks = TrailMasks::of_marks(SIZE, &frames);
        masks.grow(growth, &CancelToken::never());
        masks
    }

    /// A rectangle's extent is its sides: 60 × 3 pixels, whichever side lies along x. A single pixel
    /// is 1 × 1, and a diagonal of 50 pixels √2 as long as 50 with no pixel's square turned:
    /// variances (50² − 1)/12 + 1/12 along each axis and (50² − 1)/12 across them.
    #[test]
    fn an_extent_is_a_rectangles_sides() {
        let extent = |width: usize, height: usize| {
            let poss =
                (0..height).flat_map(|y| (0..width).map(move |x| USizeVec2::new(700 + x, y)));
            Extent::of(poss)
        };
        for (found, length, width) in [
            (extent(60, 3), 60.0, 3.0),
            (extent(3, 60), 60.0, 3.0),
            (extent(1, 1), 1.0, 1.0),
            (
                Extent::of((0..50).map(USizeVec2::splat)),
                (2.0f64 * 2499.0 + 1.0).sqrt(),
                1.0,
            ),
        ] {
            assert!((found.length - length).abs() < 1e-9, "{found:?}");
            assert!((found.width - width).abs() < 1e-6, "{found:?}");
        }
    }

    /// A line of 40 pixels across a word's edge is a trail at a least length of 40, and not at 41.
    /// Grown by 2 it takes the disk of 2 around each pixel: 2 rows either side, the outer ones no
    /// longer than the line and the inner ones and its own 1 and 2 pixels past its ends. The other
    /// frame's marks, a square of 40, grow nothing and go, and so does a lone pixel.
    #[test]
    fn a_line_grows_and_a_blob_does_not() {
        let line: Vec<_> = (50..90).map(|x| USizeVec2::new(x, 30)).collect();
        let mut square: Vec<_> = (30..70)
            .flat_map(|y| (30..70).map(move |x| USizeVec2::new(x, y)))
            .collect();
        square.push(USizeVec2::new(120, 90));
        let growth = |min_length_px| TrailGrowth {
            min_length_px,
            grow_px: 2,
        };
        let masks = grown(growth(40), &[square.clone(), line.clone()]);
        assert_eq!(marked(&masks, 0), []);
        let expected: Vec<_> = [(28, 0), (29, 1), (30, 2), (31, 1), (32, 0)]
            .into_iter()
            .flat_map(|(y, past)| (50 - past..90 + past).map(move |x| (x, y)))
            .collect();
        assert_eq!(marked(&masks, 1), expected);
        assert!(masks.touches(28..29) && masks.touches(0..100));
        assert!(!masks.touches(0..28) && !masks.touches(33..100));

        let masks = grown(growth(41), &[square, line]);
        assert!(!masks.touches(0..100));
    }

    /// A gap of two pixels does not end a trail and one of three does: two lines of 30 pixels are
    /// one of 60 or neither.
    #[test]
    fn a_trail_bridges_a_gap_of_two_pixels() {
        let broken = |gap: usize| {
            let line = (10..40)
                .chain(40 + gap..70 + gap)
                .map(|x| USizeVec2::new(x, 5))
                .collect();
            let growth = TrailGrowth {
                min_length_px: 50,
                grow_px: 1,
            };
            marked(&grown(growth, &[line]), 0).len()
        };
        // The line's 60 pixels and the 2 past its ends, 2 in the gap, and 30 above and below each
        // part.
        assert_eq!(broken(2), 60 + 2 + 2 + 120);
        assert_eq!(broken(3), 0);
    }
}
