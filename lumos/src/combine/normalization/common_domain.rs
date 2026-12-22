//! The pixels two frames both cover.
//!
//! Normalization compares a frame with the reference, so it can only measure where both have real
//! data: the intersection of the pixels each contributes at, by the same [`FrameGate`] the combine
//! gathers by. Held as one bit per pixel and accumulated 64 predicate results at a time, so
//! intersecting is one read-modify-write per word.
//!
//! Confidence needs no pass of its own: it is positive wherever coverage is, so it could only
//! remove a pixel the coverage floor already removed.

use std::slice;

use common::CancelToken;

use crate::bit_buffer2::BitBuffer2;
use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::frame_gate::FrameGate;
use crate::error::Cancelled;
use crate::frame_store::stratified_samples::SAMPLE_LIMIT;
use crate::math::statistics::radix_median::RadixMedian;
use common::USize2;
use glam::USizeVec2;

/// Pixels per word of the mask, which is one row: word `w` covers pixels `64w..64w + 64`.
const WORD_BITS: usize = u64::BITS as usize;

const _: () = assert!(
    CancelToken::POLL_CHUNK.is_multiple_of(WORD_BITS),
    "a gather chunk starts on a mask word"
);

#[derive(Debug)]
pub(crate) struct CommonDomain {
    /// One bit per pixel — a `Vec<bool>` here costs 36 MiB on a 6K frame against 4.5 MiB packed.
    pub(super) valid: BitBuffer2,
    pub(super) sample_count: usize,
}

impl CommonDomain {
    /// The all-valid mask an intersection starts from: one bit per pixel, one row, whose words
    /// the walks over a domain read whole.
    ///
    /// Its own function so the tests weigh exactly what [`Self::build`] allocates.
    fn full_mask(pixel_count: usize) -> BitBuffer2 {
        BitBuffer2::new_filled(USize2::new(pixel_count, 1), true)
    }

    /// The bytes a domain over `pixel_count` pixels holds: its mask.
    pub(crate) const fn heap_bytes(pixel_count: usize) -> usize {
        BitBuffer2::heap_bytes(USize2::new(pixel_count, 1))
    }

    /// The pixels of `channel` both `frames` contribute at, each its frame's whole planes; `None`
    /// when they share none.
    ///
    /// One span after another: its caller is already parallel over its pairs, and parallel loops do
    /// not nest.
    pub(super) fn build(
        frames: [&FrameChunk<'_>; 2],
        channel: usize,
        cancel: &CancelToken,
    ) -> Result<Option<Self>, Cancelled> {
        let pixel_count = frames[0].channels[channel].len();
        let mut valid = Self::full_mask(pixel_count);
        for gate in frames.map(|frame| FrameGate::of_chunk(frame, channel)) {
            if !gate.everywhere() {
                intersect(&mut valid, pixel_count, cancel, |idx| {
                    gate.sample(idx).is_some()
                })?;
            }
        }
        Ok(Self::of_mask(valid))
    }

    /// The domain `valid` holds; `None` when it holds no pixel.
    fn of_mask(valid: BitBuffer2) -> Option<Self> {
        let sample_count = valid.count_ones();
        (sample_count > 0).then_some(Self {
            valid,
            sample_count,
        })
    }

    /// The pixels of this domain over an image of `size` at whose position `keeps` holds — the
    /// photosites of one color of a mosaic, for one — or `None` when it keeps none of them.
    pub(super) fn restricted(
        &self,
        size: USize2,
        keeps: impl Fn(USizeVec2) -> bool,
        cancel: &CancelToken,
    ) -> Result<Option<Self>, Cancelled> {
        let mut valid = self.valid.clone();
        intersect(&mut valid, size.pixel_count(), cancel, |idx| {
            keeps(USizeVec2::new(idx % size.width, idx / size.width))
        })?;
        Ok(Self::of_mask(valid))
    }

    /// `values`' median over the domain.
    ///
    /// The median is exact and holds no copy of the plane: `median`'s histogram, which the caller
    /// reuses across planes, ranks the domain's values in two walks. A copy per plane measured at
    /// once would be a plane per worker, which no memory plan charges.
    pub(super) fn median(
        &self,
        values: &[f32],
        median: &mut RadixMedian,
        cancel: &CancelToken,
    ) -> Result<f32, Cancelled> {
        let mut high = median.high_pass();
        self.for_each_in(values, cancel, |run| high.add_all(run))?;
        debug_assert_eq!(high.len(), self.sample_count, "the walk visits the domain");
        let mut low = high.finish();
        self.for_each_in(values, cancel, |run| low.add_all(run))?;
        Ok(low.median())
    }

    /// Call `visit` with the values of `values` the domain holds, in pixel order: a mask word's 64
    /// values as one run when it holds them all, the others one value a run.
    fn for_each_in(
        &self,
        values: &[f32],
        cancel: &CancelToken,
        mut visit: impl FnMut(&[f32]),
    ) -> Result<(), Cancelled> {
        for (chunk, chunk_values) in values.chunks(CancelToken::POLL_CHUNK).enumerate() {
            Cancelled::check(cancel)?;
            let base = chunk * CancelToken::POLL_CHUNK;
            let end = base + chunk_values.len();
            // A chunk starts on a word, so its words are read once each instead of a bit lookup per
            // pixel, and a full word's pixels go on as one run.
            let words = &self.valid.row_words(0)[base / WORD_BITS..end.div_ceil(WORD_BITS)];
            for (offset, &word) in words.iter().enumerate() {
                let word_base = offset * WORD_BITS;
                if word == u64::MAX {
                    visit(&chunk_values[word_base..word_base + WORD_BITS]);
                    continue;
                }
                let mut bits = word;
                while bits != 0 {
                    let bit = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    visit(slice::from_ref(&chunk_values[word_base + bit]));
                }
            }
        }
        Ok(())
    }

    /// Up to [`SAMPLE_LIMIT`] pixel indices, ascending and evenly spread by rank over the pixels
    /// the domain holds, as [`StratifiedSamples`] spreads them over every pixel: the `k`-th of `m`
    /// is the one of rank `⌊k·n/m⌋` among the `n`. Into `idxs`, cleared first.
    ///
    /// [`StratifiedSamples`]: crate::frame_store::stratified_samples::StratifiedSamples
    pub(super) fn stratified_idxs(
        &self,
        idxs: &mut Vec<usize>,
        cancel: &CancelToken,
    ) -> Result<(), Cancelled> {
        let sample_count = self.sample_count;
        let retained = sample_count.min(SAMPLE_LIMIT);
        idxs.clear();
        idxs.reserve_exact(retained);
        let mut rank = 0;
        // The cancel poll runs per word group rather than per pixel.
        for (group, words) in self
            .valid
            .row_words(0)
            .chunks(CancelToken::POLL_CHUNK / WORD_BITS)
            .enumerate()
        {
            Cancelled::check(cancel)?;
            for (offset, &word) in words.iter().enumerate() {
                let base = (group * (CancelToken::POLL_CHUNK / WORD_BITS) + offset) * WORD_BITS;
                let mut bits = word;
                while bits != 0 && idxs.len() < retained {
                    let bit = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if rank == idxs.len() * sample_count / retained {
                        idxs.push(base + bit);
                    }
                    rank += 1;
                }
            }
        }
        debug_assert_eq!(idxs.len(), retained);
        Ok(())
    }
}

/// Intersect `valid`, a mask over `pixel_count` pixels, with the pixels `is_valid` names; past the
/// last pixel a word's bits stay clear.
fn intersect(
    valid: &mut BitBuffer2,
    pixel_count: usize,
    cancel: &CancelToken,
    is_valid: impl Fn(usize) -> bool,
) -> Result<(), Cancelled> {
    for (w, word) in valid.row_words_mut(0).iter_mut().enumerate() {
        if w % (CancelToken::POLL_CHUNK / WORD_BITS) == 0 {
            Cancelled::check(cancel)?;
        }
        let base = w * WORD_BITS;
        if base >= pixel_count {
            break;
        }
        let mut incoming = 0u64;
        for bit in 0..WORD_BITS.min(pixel_count - base) {
            if is_valid(base + bit) {
                incoming |= 1u64 << bit;
            }
        }
        *word &= incoming;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::bit_buffer2::BitBuffer2;
    use crate::combine::normalization::common_domain::CommonDomain;

    /// The mask is one bit per pixel, not one byte; [`CommonDomain::heap_bytes`] is what it holds,
    /// and it holds no pixel past the plane.
    ///
    /// A revert to `Vec<bool>` would stay correct and hold eight times the mask, 36 MiB against 4.5
    /// MiB at 6144².
    #[test]
    fn common_domain_mask_stays_one_bit_per_pixel() {
        for pixels in [1024 * 1024usize, 6144 * 6144] {
            let mask = CommonDomain::full_mask(pixels);
            let packed = BitBuffer2::heap_bytes(mask.size());
            let unpacked = pixels * size_of::<bool>();
            assert_eq!(CommonDomain::heap_bytes(pixels), packed, "{pixels} px");

            // Rows pad to 128 bits, so a single-row mask carries at most 15 bytes of slack.
            assert!(
                packed >= pixels / 8 && packed <= pixels / 8 + 16,
                "{pixels} px: {packed} B is not one bit per pixel (+padding)"
            );
            assert_eq!(
                unpacked / packed,
                8,
                "{pixels} px: packing should be 8x, got {unpacked} B unpacked vs {packed} B packed"
            );
        }

        // 1000 pixels end 40 bits into their last word, and the 24 bits past them are clear, so a
        // walk over the words reads no pixel past the plane.
        let mask = CommonDomain::full_mask(1000);
        assert!(mask.padding_is_clear());
        assert_eq!(mask.count_ones(), 1000);
    }
}
