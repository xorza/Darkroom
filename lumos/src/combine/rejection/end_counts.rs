//! [`EndCounts`]: how many samples left a pixel at each end of its sorted samples.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EndCounts {
    pub(crate) low: usize,
    pub(crate) high: usize,
}

impl EndCounts {
    pub(crate) const NONE: Self = Self { low: 0, high: 0 };

    pub(crate) const fn merged(self, other: Self) -> Self {
        Self {
            low: self.low + other.low,
            high: self.high + other.high,
        }
    }
}
