//! [`FlagCounts`]: how many pixels or samples hold each quality flag.

use common::par;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::image::flags::quality_flags::QualityFlags;

/// How many pixels or samples hold each of the [`QualityFlags`]. One that holds two flags counts
/// under both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlagCounts([u64; 8]);

impl FlagCounts {
    /// Entry `i` of `per_bit` counts the flag `1 << i`.
    pub(crate) const fn from_per_bit(per_bit: [u64; 8]) -> Self {
        Self(per_bit)
    }

    /// Entry `i` counts the flag `1 << i`.
    pub(crate) const fn per_bit(&self) -> &[u64; 8] {
        &self.0
    }

    /// # Panics
    ///
    /// If `flag` is not a single flag.
    pub const fn count(&self, flag: QualityFlags) -> u64 {
        self.0[flag.idx()]
    }

    pub const fn any_of(&self, flags: QualityFlags) -> bool {
        let mut bit = 0;
        while bit < self.0.len() {
            if self.0[bit] > 0 && flags.byte() & (1 << bit) != 0 {
                return true;
            }
            bit += 1;
        }
        false
    }

    pub(crate) const fn any(&self) -> bool {
        self.any_of(QualityFlags::from_byte(u8::MAX))
    }

    pub(crate) const fn any_other_than(&self, except: QualityFlags) -> bool {
        self.any_of(QualityFlags::from_byte(!except.byte()))
    }

    /// Count one more under each flag `flags` holds.
    #[inline]
    pub(crate) const fn tally(&mut self, flags: QualityFlags) {
        let mut remaining = flags.byte();
        while remaining != 0 {
            self.0[remaining.trailing_zeros() as usize] += 1;
            remaining &= remaining - 1;
        }
    }

    /// Count one less under each flag `flags` holds.
    pub(crate) const fn untally(&mut self, flags: QualityFlags) {
        let mut remaining = flags.byte();
        while remaining != 0 {
            self.0[remaining.trailing_zeros() as usize] -= 1;
            remaining &= remaining - 1;
        }
    }

    pub(crate) const fn merged(mut self, other: Self) -> Self {
        let mut bit = 0;
        while bit < self.0.len() {
            self.0[bit] += other.0[bit];
            bit += 1;
        }
        self
    }

    /// These counts without `part`, a share of them.
    pub(crate) const fn less(mut self, part: Self) -> Self {
        let mut bit = 0;
        while bit < self.0.len() {
            self.0[bit] -= part.0[bit];
            bit += 1;
        }
        self
    }

    /// The counts of `bytes`, each a pixel's flags, tallied in parallel spans.
    pub(crate) fn of(bytes: &[u8]) -> Self {
        par::chunks(bytes, 1 << 16)
            .map(|span| {
                let mut counts = Self::default();
                for &byte in span {
                    counts.tally(QualityFlags::from_byte(byte));
                }
                counts
            })
            .reduce(Self::default, Self::merged)
    }
}

#[cfg(test)]
mod tests {
    use crate::image::flags::flag_counts::FlagCounts;
    use crate::image::flags::quality_flags::QualityFlags;

    /// Each flag a pixel holds counts once: of the bytes `[SATURATED | DEFECT, DEFECT, 0,
    /// COSMIC_RAY | DEFECT]`, DEFECT is in 3, SATURATED and COSMIC_RAY in 1 each, and NO_DATA in
    /// none. Two workers' counts merge to twice each, and `any_of` sees a
    /// flag only where it was counted.
    #[test]
    fn each_flag_a_pixel_holds_counts_once() {
        let bytes = [
            QualityFlags::SATURATED.union(QualityFlags::DEFECT),
            QualityFlags::DEFECT,
            QualityFlags::default(),
            QualityFlags::COSMIC_RAY.union(QualityFlags::DEFECT),
        ]
        .map(QualityFlags::byte);
        let counts = FlagCounts::of(&bytes);
        let expected = [
            (QualityFlags::DEFECT, 3),
            (QualityFlags::SATURATED, 1),
            (QualityFlags::COSMIC_RAY, 1),
            (QualityFlags::NO_DATA, 0),
        ];
        for (flag, count) in expected {
            assert_eq!(counts.count(flag), count, "{flag:?}");
        }
        assert!(counts.any());
        assert!(counts.any_of(QualityFlags::NO_DATA.union(QualityFlags::COSMIC_RAY)));
        assert!(!counts.any_of(QualityFlags::NO_DATA.union(QualityFlags::REPAIRED)));
        assert!(!FlagCounts::default().any());

        let totals = counts.merged(counts);
        for (flag, count) in expected {
            assert_eq!(totals.count(flag), 2 * count, "{flag:?}");
        }
    }
}
