//! The square erosion [`BitBuffer2::erode_square`] runs.

use common::par;
use rayon::iter::{IndexedParallelIterator, ParallelIterator};

use crate::bit_buffer2::BitBuffer2;
use crate::bit_buffer2::dilation;

/// Erode `mask` in place by the square of `radius`: a set pixel stays where every pixel of the frame
/// within `radius` of it on both axes is set. It undoes a square dilation clipped to the frame,
/// which is why what lies outside the frame counts as set. `scratch`, of the mask's size, holds the
/// rows meanwhile, and keeps its padding clear.
///
/// A row pass on packed words, then a column pass that ANDs the rows of the window; a clear word is
/// skipped in both, so a sparse mask costs a load per word.
pub(super) fn erode_mask(mask: &mut BitBuffer2, radius: usize, scratch: &mut BitBuffer2) {
    debug_assert_eq!(mask.size, scratch.size, "size mismatch");
    // A smear reaches one word either way, so a single pass covers radius ≤ 63.
    debug_assert!(radius <= 63, "erosion radius must be <= 63, got {radius}");
    let words_per_row = mask.words_per_row();
    if radius == 0 || words_per_row == 0 {
        return;
    }
    let height = mask.size.height;
    let used_words = mask.size.width.div_ceil(64);
    let last_word_mask = mask.last_word_mask();
    par::chunks_mut(&mut scratch.words, words_per_row)
        .zip(par::chunks(&mask.words, words_per_row))
        .for_each(|(out_row, row)| {
            out_row.fill(0);
            // The clear pixels of the frame: past its edges none, so none reaches in from there.
            let clear = |word_idx: usize| {
                let inside = if word_idx + 1 == used_words {
                    last_word_mask
                } else {
                    u64::MAX
                };
                !row[word_idx] & inside
            };
            for (word_idx, out) in out_row[..used_words].iter_mut().enumerate() {
                let set = row[word_idx];
                if set == 0 {
                    continue;
                }
                let prev = if word_idx > 0 { clear(word_idx - 1) } else { 0 };
                let next = if word_idx + 1 < used_words {
                    clear(word_idx + 1)
                } else {
                    0
                };
                *out = set & !dilation::smear(prev, clear(word_idx), next, radius);
            }
        });
    let rows = &scratch.words;
    par::chunks_mut(&mut mask.words, words_per_row)
        .enumerate()
        .for_each(|(y, out_row)| {
            let window = y.saturating_sub(radius)..=(y + radius).min(height - 1);
            for (word_idx, out) in out_row[..used_words].iter_mut().enumerate() {
                let mut kept = rows[y * words_per_row + word_idx];
                for source_y in window.clone() {
                    if kept == 0 {
                        break;
                    }
                    kept &= rows[source_y * words_per_row + word_idx];
                }
                *out = kept;
            }
        });
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use glam::USizeVec2;

    use crate::bit_buffer2::BitBuffer2;
    use crate::internals::test_rng::TestRng;

    /// `mask` dilated by the square of `radius`, clipped to the frame.
    fn grown(mask: &BitBuffer2, radius: usize) -> BitBuffer2 {
        let size = mask.size;
        let mut grown = BitBuffer2::new_default(size);
        for idx in 0..size.pixel_count() {
            grown.set(idx, mask.any_in_square(size.point_of(idx), radius));
        }
        grown
    }

    /// The erosion of one bit's square dilation is that bit, at the middle, in the corner and in
    /// the last column of a frame 100 wide, whose last word holds 36 pixels.
    #[test]
    fn an_erosion_undoes_the_dilation_of_a_pixel() {
        let size = USize2::new(100, 40);
        for at in [(50, 20), (0, 0), (99, 17), (64, 39)] {
            let mut pixel = BitBuffer2::new_default(size);
            pixel.set_at(USizeVec2::new(at.0, at.1), true);
            let mut mask = grown(&pixel, 5);
            mask.erode_square(5, &mut BitBuffer2::new_filled(size, true));
            assert_eq!(mask, pixel, "{at:?}");
        }
    }

    /// Against the definition, over dense noise at radii within a word and at the most a pass
    /// covers: a pixel stays where no clear pixel lies in its square. The scratch's padding is
    /// clear after.
    #[test]
    fn an_erosion_keeps_the_pixels_with_a_whole_square() {
        for (size, radius, clear_share) in [
            (USize2::new(130, 37), 1, 0.1),
            (USize2::new(130, 37), 5, 0.01),
            (USize2::new(200, 90), 63, 0.0001),
            (USize2::new(3, 2), 8, 0.1),
        ] {
            let mut rng = TestRng::new(5);
            let mut clear = BitBuffer2::new_default(size);
            for idx in 0..size.pixel_count() {
                clear.set(idx, rng.next_f32() < clear_share);
            }
            let mut mask = BitBuffer2::new_filled(size, true);
            for idx in 0..size.pixel_count() {
                mask.set(idx, !clear.get(idx));
            }
            let mut scratch = BitBuffer2::new_filled(size, true);
            mask.erode_square(radius, &mut scratch);
            for idx in 0..size.pixel_count() {
                assert_eq!(
                    mask.get(idx),
                    !clear.any_in_square(size.point_of(idx), radius),
                    "{size:?}, radius {radius}, {:?}",
                    size.point_of(idx)
                );
            }
            assert!(mask.count_ones() > 0, "{size:?}, radius {radius}");
            let mut within = scratch.clone();
            within.fill_from_predicate(|idx| scratch.get(idx));
            assert_eq!(within, scratch, "padding");
        }
    }
}
