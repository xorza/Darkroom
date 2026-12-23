//! [`SortNetwork`]: a fixed sequence of compare-exchanges that sorts any column of its length.

use simd::Kernel;

use crate::combine::reducer::sample_lanes::{LANES, Lanes};
use crate::combine::rejection::batch::simd::Middles;

/// Batcher's merge exchange (Knuth, *TAOCP* 3, §5.2.2, algorithm M) over `count` samples: every
/// column takes the same exchanges, so a vector runs eight at once.
#[derive(Debug, Clone)]
pub(crate) struct SortNetwork {
    count: usize,
    /// Each exchange leaves the smaller sample at the first position.
    comparators: Vec<(u32, u32)>,
}

/// The two ranks a median is read off, and the network that puts them in place.
#[derive(Debug, Clone)]
pub(crate) struct MedianNetwork {
    pub(super) network: SortNetwork,
}

impl SortNetwork {
    pub(crate) fn of_count(count: usize) -> Self {
        debug_assert!(u32::try_from(count).is_ok());
        let mut comparators = Vec::new();
        if count < 2 {
            return Self { count, comparators };
        }
        let top = count.next_power_of_two() / 2;
        let mut p = top;
        while p > 0 {
            let mut q = top;
            let mut residue = 0;
            let mut distance = p;
            loop {
                comparators.extend(
                    (0..count - distance)
                        .filter(|idx| idx & p == residue)
                        .map(|idx| (idx as u32, (idx + distance) as u32)),
                );
                if q == p {
                    break;
                }
                distance = q - p;
                q /= 2;
                residue = p;
            }
            p /= 2;
        }
        Self { count, comparators }
    }

    pub(crate) const fn count(&self) -> usize {
        self.count
    }

    pub(super) fn comparators(&self) -> &[(u32, u32)] {
        &self.comparators
    }

    /// The exchanges that decide what ends at `ranks`, the rest left out.
    fn deciding(mut self, ranks: [usize; 2]) -> Self {
        let mut read = vec![false; self.count];
        for rank in ranks {
            read[rank] = true;
        }
        let mut kept: Vec<(u32, u32)> = Vec::with_capacity(self.comparators.len());
        for &(low, high) in self.comparators.iter().rev() {
            if read[low as usize] || read[high as usize] {
                read[low as usize] = true;
                read[high as usize] = true;
                kept.push((low, high));
            }
        }
        kept.reverse();
        self.comparators = kept;
        self
    }
}

impl MedianNetwork {
    /// The network for columns of `count` slots, one at least.
    pub(crate) fn of_count(count: usize) -> Self {
        debug_assert!(count > 0);
        let ranks = Self::ranks(count);
        Self {
            network: SortNetwork::of_count(count).deciding(ranks),
        }
    }

    /// The median of each pixel's samples, NaN with none: `counts` a pixel, those `values` holds as
    /// finite.
    pub(crate) fn medians(
        &self,
        values: &[Lanes],
        counts: [usize; LANES],
        work: &mut [Lanes],
    ) -> Lanes {
        let [low, high] = Middles {
            values,
            network: self,
            work,
        }
        .dispatch();
        let mut medians = [f32::NAN; LANES];
        for lane in (0..LANES).filter(|&lane| counts[lane] > 0) {
            medians[lane] = self.median(counts[lane], [low[lane], high[lane]]);
        }
        medians
    }

    /// The two ranks beside the middle of `slots`, one twice for a single slot.
    ///
    /// They hold the median of any part of the slots when what is absent is padded by turns with
    /// `+∞` and `−∞`, the first `+∞`: that keeps the middle of the present ones at the middle.
    pub(super) const fn ranks(slots: usize) -> [usize; 2] {
        let high = slots / 2;
        [high.saturating_sub(1), high]
    }

    /// The median of a column with `present` of its slots, one at least, from what the network left
    /// at [`Self::ranks`]: the middle one of an odd count, the mean of the two middle ones of an
    /// even count.
    const fn median(&self, present: usize, [low, high]: [f32; 2]) -> f32 {
        if present.is_multiple_of(2) {
            low.midpoint(high)
        } else if self.network.count.is_multiple_of(2) {
            low
        } else {
            high
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::combine::rejection::batch::sort_network::{MedianNetwork, SortNetwork};

    /// A network sorts every input when it sorts every one of zeros and ones (Knuth, §5.3.4), so
    /// all 2ⁿ of those prove it up to 12 slots. Merge exchange takes 63 comparators at 16 and 191
    /// at 32 (*ibid.*, table 5.3.4-1 and `(p² − p + 4)·2^(p−2) − 1`).
    #[test]
    fn a_network_sorts_every_column() {
        for count in 1..=12usize {
            let network = SortNetwork::of_count(count);
            for bits in 0..1u32 << count {
                let mut column: Vec<bool> = (0..count).map(|idx| (bits >> idx) & 1 == 1).collect();
                exchange(&network, &mut column);
                assert!(column.is_sorted(), "{count}: {bits:b}");
            }
        }
        for (count, comparators) in [(2, 1), (4, 5), (8, 19), (16, 63), (32, 191)] {
            assert_eq!(
                SortNetwork::of_count(count).comparators().len(),
                comparators
            );
        }
    }

    /// The median network puts the same samples at the middle ranks as the whole sort, for every
    /// column of zeros and ones, with fewer exchanges.
    #[test]
    fn a_median_network_decides_the_middle_ranks() {
        for count in 1..=12usize {
            let whole = SortNetwork::of_count(count);
            let median = MedianNetwork::of_count(count);
            for bits in 0..1u32 << count {
                let column: Vec<bool> = (0..count).map(|idx| (bits >> idx) & 1 == 1).collect();
                let (mut sorted, mut middle) = (column.clone(), column);
                exchange(&whole, &mut sorted);
                exchange(&median.network, &mut middle);
                for rank in MedianNetwork::ranks(count) {
                    assert_eq!(middle[rank], sorted[rank], "{count}: {bits:b} at {rank}");
                }
            }
        }
        let count = |slots| MedianNetwork::of_count(slots).network.comparators().len();
        assert!(count(30) < SortNetwork::of_count(30).comparators().len());
    }

    /// Any present part of a column, the rest padded by turns, has its median where the network
    /// reads it: of 1, 2, … the first `present` in `slots`, `(present + 1)/2`.
    #[test]
    fn padding_keeps_the_median_in_the_middle() {
        for slots in 1..=9usize {
            let network = MedianNetwork::of_count(slots);
            for present in 1..=slots {
                let mut column: Vec<f32> = (0..slots)
                    .map(|idx| {
                        if idx < present {
                            (idx + 1) as f32
                        } else if (idx - present).is_multiple_of(2) {
                            f32::INFINITY
                        } else {
                            f32::NEG_INFINITY
                        }
                    })
                    .collect();
                exchange(&network.network, &mut column);
                let middle = MedianNetwork::ranks(slots).map(|rank| column[rank]);
                assert_eq!(
                    network.median(present, middle),
                    (present + 1) as f32 / 2.0,
                    "{present} of {slots}"
                );
            }
        }
    }

    fn exchange<T: PartialOrd>(network: &SortNetwork, column: &mut [T]) {
        for &(low, high) in network.comparators() {
            if column[low as usize] > column[high as usize] {
                column.swap(low as usize, high as usize);
            }
        }
    }
}
