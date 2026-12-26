//! [`RadixMedian`]: the exact median of values read twice, in fixed memory.
//!
//! A median by selection needs the values in one buffer, which for a full plane is the plane
//! again. Ranking the values by their bits needs only a histogram: the first pass counts the high
//! half of each value's key and finds the bin holding the middle rank, the second counts the low
//! half of the values in that bin. The keys order the values as [`f32::total_cmp`] does, so the
//! median is bit for bit that of [`median_mut`](crate::math::statistics::median_mut).

use common::par;
use rayon::prelude::*;

use crate::math::statistics::float;

/// Bins per pass: one for each value of a 16-bit half of a key.
const BINS: usize = 1 << 16;

/// The histogram both passes count into, kept across medians: 256 KiB, allocated by the first
/// median, so a caller that may need none holds none.
#[derive(Debug, Default)]
pub(crate) struct RadixMedian {
    counts: Vec<u32>,
}

#[derive(Debug)]
pub(crate) struct HighPass<'a> {
    counts: &'a mut [u32],
    len: usize,
}

#[derive(Debug)]
pub(crate) struct LowPass<'a> {
    counts: &'a mut [u32],
    middle: Middle,
}

#[derive(Debug, Clone, Copy)]
enum Middle {
    /// Both middle ranks, or the one of an odd count, in the bin `high` of `len` values; `rank` is
    /// the lower middle's rank among the values the second pass counts by the low half of their
    /// key.
    OneBin {
        high: u32,
        len: u32,
        rank: u32,
        even: bool,
    },
    /// The lower middle is the greatest value of bin `lower`, and the upper middle the least of
    /// the next occupied bin, `upper`.
    Split {
        lower: u32,
        upper: u32,
        lower_max: u32,
        upper_min: u32,
    },
}

impl RadixMedian {
    pub(crate) const HISTOGRAM_BYTES: usize = BINS * size_of::<u32>();

    /// Start a median: feed every value to the pass this returns, then every value again to the
    /// pass that one finishes into.
    pub(crate) fn high_pass(&mut self) -> HighPass<'_> {
        self.counts.clear();
        self.counts.resize(BINS, 0);
        HighPass {
            counts: &mut self.counts,
            len: 0,
        }
    }

    /// The median of the values that `each(part, read)` hands to `read` in runs, over every part
    /// below `parts`, `None` where they are none. The parts are counted in parallel, each into a
    /// histogram of its own ([`Self::HISTOGRAM_BYTES`]), and each is asked for twice.
    ///
    /// # Panics
    /// For no parts, and in a parallel loop's body.
    pub(crate) fn of_parts(
        parts: usize,
        each: impl Fn(usize, &mut dyn FnMut(&[f32])) + Sync,
    ) -> Option<f32> {
        let mut histograms: Vec<Self> = (0..parts).map(|_| Self::default()).collect();
        let mut highs: Vec<HighPass<'_>> = histograms.iter_mut().map(Self::high_pass).collect();
        par::iter_mut(&mut highs)
            .enumerate()
            .for_each(|(part, high)| each(part, &mut |values| high.add_all(values)));

        let mut whole = highs.pop().expect("a median counts one part at least");
        for part in &highs {
            whole.absorb(part);
        }
        if whole.len() == 0 {
            return None;
        }
        let whole = whole.finish();
        let mut lows: Vec<LowPass<'_>> = highs
            .into_iter()
            .map(|high| high.for_middle(whole.middle))
            .collect();
        lows.push(whole);
        par::iter_mut(&mut lows)
            .enumerate()
            .for_each(|(part, low)| each(part, &mut |values| low.add_all(values)));

        let mut whole = lows.pop().expect("the whole's own part");
        for part in &lows {
            whole.absorb(part);
        }
        Some(whole.median())
    }
}

impl<'a> HighPass<'a> {
    #[inline]
    pub(crate) const fn add(&mut self, value: f32) {
        self.counts[(float::unsigned_key(value) >> 16) as usize] += 1;
        self.len += 1;
    }

    /// Count every value of `values`, as [`Self::add`] counts one: eight keys at a time, so the
    /// key's map vectorizes and only the increments are one by one.
    #[inline]
    pub(crate) fn add_all(&mut self, values: &[f32]) {
        let (octets, rest) = values.as_chunks::<8>();
        for octet in octets {
            for key in octet.map(float::unsigned_key) {
                self.counts[(key >> 16) as usize] += 1;
            }
        }
        for &value in rest {
            self.counts[(float::unsigned_key(value) >> 16) as usize] += 1;
        }
        self.len += values.len();
    }

    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// The second pass over this pass's own values, for a `middle` a whole of parts found.
    fn for_middle(self, middle: Middle) -> LowPass<'a> {
        self.counts.fill(0);
        LowPass {
            counts: self.counts,
            middle,
        }
    }

    /// Take in the values `part` counted.
    fn absorb(&mut self, part: &HighPass<'_>) {
        add_counts(self.counts, part.counts);
        self.len += part.len;
    }

    pub(crate) fn finish(self) -> LowPass<'a> {
        let Self { counts, len } = self;
        assert!(len > 0, "the median of no values");
        assert!(
            u32::try_from(len).is_ok(),
            "{len} values overflow a bin count"
        );
        let even = len % 2 == 0;
        let lower_rank = if even { len / 2 - 1 } else { len / 2 };
        let Rank { bin: lower, below } = Rank::of(counts, lower_rank);
        let in_bin = counts[lower as usize] as usize;
        let middle = if !even || lower_rank + 1 < below + in_bin {
            counts.fill(0);
            Middle::OneBin {
                high: lower,
                len: in_bin as u32,
                rank: (lower_rank - below) as u32,
                even,
            }
        } else {
            let upper = (lower + 1..BINS as u32)
                .find(|&bin| counts[bin as usize] > 0)
                .expect("the upper middle lies above the lower");
            Middle::Split {
                lower,
                upper,
                lower_max: 0,
                upper_min: u32::MAX,
            }
        };
        LowPass { counts, middle }
    }
}

impl LowPass<'_> {
    /// Take in the values `part` read.
    fn absorb(&mut self, part: &LowPass<'_>) {
        match (&mut self.middle, part.middle) {
            (Middle::OneBin { .. }, Middle::OneBin { .. }) => {
                add_counts(self.counts, part.counts);
            }
            (
                Middle::Split {
                    lower_max,
                    upper_min,
                    ..
                },
                Middle::Split {
                    lower_max: part_max,
                    upper_min: part_min,
                    ..
                },
            ) => {
                *lower_max = (*lower_max).max(part_max);
                *upper_min = (*upper_min).min(part_min);
            }
            (Middle::OneBin { .. }, Middle::Split { .. })
            | (Middle::Split { .. }, Middle::OneBin { .. }) => {
                unreachable!("a part reads for the middle of its whole")
            }
        }
    }

    #[inline]
    pub(crate) fn add(&mut self, value: f32) {
        let key = float::unsigned_key(value);
        match &mut self.middle {
            Middle::OneBin { high, .. } => {
                if key >> 16 == *high {
                    self.counts[(key & 0xFFFF) as usize] += 1;
                }
            }
            Middle::Split {
                lower,
                upper,
                lower_max,
                upper_min,
            } => {
                let high = key >> 16;
                if high == *lower {
                    *lower_max = (*lower_max).max(key);
                } else if high == *upper {
                    *upper_min = (*upper_min).min(key);
                }
            }
        }
    }

    /// Read every value of `values`, as [`Self::add`] reads one. Eight keys are tested at a time
    /// and only those in the middle bins go on.
    #[inline]
    pub(crate) fn add_all(&mut self, values: &[f32]) {
        let (octets, rest) = values.as_chunks::<8>();
        match &mut self.middle {
            Middle::OneBin { high, .. } => {
                let high = *high;
                for octet in octets {
                    let keys = octet.map(float::unsigned_key);
                    if keys.iter().any(|&key| key >> 16 == high) {
                        for key in keys {
                            if key >> 16 == high {
                                self.counts[(key & 0xFFFF) as usize] += 1;
                            }
                        }
                    }
                }
            }
            Middle::Split {
                lower,
                upper,
                lower_max,
                upper_min,
            } => {
                for octet in octets {
                    for key in octet.map(float::unsigned_key) {
                        let high = key >> 16;
                        *lower_max = (*lower_max).max(if high == *lower { key } else { 0 });
                        *upper_min = (*upper_min).min(if high == *upper { key } else { u32::MAX });
                    }
                }
            }
        }
        for &value in rest {
            self.add(value);
        }
    }

    /// The median of the values both passes saw: the middle one of an odd count, the mean of the
    /// two middle ones of an even count.
    pub(crate) fn median(self) -> f32 {
        let (lower, upper) = match self.middle {
            Middle::OneBin {
                high,
                len,
                rank,
                even,
            } => {
                debug_assert_eq!(
                    self.counts.iter().sum::<u32>(),
                    len,
                    "the second pass saw other values than the first"
                );
                let Rank { bin: low, below } = Rank::of(self.counts, rank as usize);
                let lower = (high << 16) | low;
                if !even {
                    return float::from_unsigned_key(lower);
                }
                let upper = if (rank as usize) + 1 < below + self.counts[low as usize] as usize {
                    lower
                } else {
                    let next = (low + 1..BINS as u32)
                        .find(|&bin| self.counts[bin as usize] > 0)
                        .expect("the upper middle lies in the same bin");
                    (high << 16) | next
                };
                (lower, upper)
            }
            Middle::Split {
                lower,
                upper,
                lower_max,
                upper_min,
            } => {
                // The second pass saw the first's values.
                debug_assert_eq!(lower_max >> 16, lower);
                debug_assert_eq!(upper_min >> 16, upper);
                (lower_max, upper_min)
            }
        };
        f32::midpoint(
            float::from_unsigned_key(lower),
            float::from_unsigned_key(upper),
        )
    }
}

fn add_counts(counts: &mut [u32], part: &[u32]) {
    for (count, part) in counts.iter_mut().zip(part) {
        *count += part;
    }
}

/// Where a rank falls in a histogram: the bin that holds it, and the count of values in the bins
/// below that one.
#[derive(Debug, Clone, Copy)]
struct Rank {
    bin: u32,
    below: usize,
}

impl Rank {
    fn of(counts: &[u32], rank: usize) -> Self {
        let mut below = 0;
        for (bin, &count) in counts.iter().enumerate() {
            let count = count as usize;
            if rank < below + count {
                return Self {
                    bin: bin as u32,
                    below,
                };
            }
            below += count;
        }
        unreachable!("rank {rank} lies past the {below} values counted")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::statistics;

    fn radix_median(values: &[f32]) -> f32 {
        let mut median = RadixMedian::default();
        let mut high = median.high_pass();
        for &value in values {
            high.add(value);
        }
        let mut low = high.finish();
        for &value in values {
            low.add(value);
        }
        low.median()
    }

    fn radix_median_in_runs(values: &[f32], run: usize) -> f32 {
        let mut median = RadixMedian::default();
        let mut high = median.high_pass();
        for chunk in values.chunks(run) {
            high.add_all(chunk);
        }
        let mut low = high.finish();
        for chunk in values.chunks(run) {
            low.add_all(chunk);
        }
        low.median()
    }

    /// Hand-ranked cases for each way the middle ranks fall:
    /// - odd: [3, −1, 2] has the middle 2;
    /// - even in one bin: 1.0 and 1.0000001 differ only in the low half, so (1 + 1.0000001)/2;
    /// - even across bins: [−2, 4] has the mean 1;
    /// - even across bins with empty bins between them: [0.25, 8, 1, 1000] has the mean of 1 and 8;
    /// - a constant set, every value in one bin and one low bin;
    /// - one value.
    #[test]
    fn the_median_falls_where_the_ranks_do() {
        let next = f32::from_bits(1.0f32.to_bits() + 1);
        for (values, expected) in [
            (vec![3.0, -1.0, 2.0], 2.0),
            (vec![next, 1.0], f32::midpoint(1.0, next)),
            (vec![-2.0, 4.0], 1.0),
            (vec![0.25, 8.0, 1.0, 1000.0], 4.5),
            (vec![0.5; 6], 0.5),
            (vec![-7.0], -7.0),
        ] {
            assert_eq!(
                radix_median(&values).to_bits(),
                expected.to_bits(),
                "{values:?}"
            );
        }
        assert_eq!(RadixMedian::of_parts(2, |_, read| read(&[])), None);
    }

    /// Cross-check against `median_mut` on sets that put the middle ranks in every position, all
    /// far from overflow: signed values on both sides of zero, both zeros, runs of duplicates, and
    /// counts from 1 to 400, odd and even. The two agree bit for bit, and so do runs of 7, which
    /// leave a remainder to every octet, and of 64, a mask word's, and the values counted in three
    /// parts, the middle one of none.
    #[test]
    fn the_median_is_bit_identical_to_selection() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for len in 1..=400 {
            let values: Vec<f32> = (0..len)
                .map(|_| match next() % 5 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => (next() % 8) as f32 * 0.125,
                    _ => (next() as i32) as f32 * 1e-9,
                })
                .collect();
            let expected = statistics::median_mut(&mut values.clone());
            assert_eq!(
                radix_median(&values).to_bits(),
                expected.to_bits(),
                "{len} values"
            );
            for run in [7, 64] {
                assert_eq!(
                    radix_median_in_runs(&values, run).to_bits(),
                    expected.to_bits(),
                    "{len} values in runs of {run}"
                );
            }
            let (first, last) = values.split_at(len / 3);
            let in_parts = RadixMedian::of_parts(3, |part, read| read([first, &[], last][part]));
            assert_eq!(
                in_parts.map(f32::to_bits),
                Some(expected.to_bits()),
                "{len} values in parts"
            );
        }
    }
}
