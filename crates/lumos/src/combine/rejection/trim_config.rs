//! Trimming: drop a fixed share of the sorted samples from each end, and average the rest.

use std::cmp::Ordering;

use crate::combine::rejection::end_counts::EndCounts;
use crate::combine::rejection::pass::{Narrowing, Pass, Proposal};
use crate::combine::rejection::percent;
use crate::combine::rejection::scratch_buffers::MethodScratch;
use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::math::statistics::spread::Spread;

/// Configuration for a trimmed mean.
///
/// Drops `⌊p·n/100⌋` samples from each end of the `n` sorted samples, and from three samples up at
/// least one from an end asked for any share, so a short stack does not become the plain mean.
/// Where that would leave fewer than the minimum of survivors, both ends drop less. It measures no
/// spread, so it works on stacks too small to estimate one from, but it drops samples from a clean
/// pixel too.
/// Siril's percentile clipping is a different method: it rejects by the deviation from the median.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrimConfig {
    /// The share to drop from each end, in percent.
    pub percent: TrimBounds,
}

/// The shares a trim drops from each end, in percent, each from 0 to 50 and together below 100.
/// A pair, as [`SigmaBounds`](crate::SigmaBounds) is, so a low share cannot pass as the high one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrimBounds {
    pub low: f32,
    pub high: f32,
}

impl TrimBounds {
    pub const fn symmetric(percent: f32) -> Self {
        Self {
            low: percent,
            high: percent,
        }
    }

    pub const fn asymmetric(low: f32, high: f32) -> Self {
        Self { low, high }
    }
}

impl Default for TrimConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TrimConfig {
    pub const DEFAULT: Self = Self {
        percent: TrimBounds::symmetric(10.0),
    };

    pub(crate) fn validate(self) -> Result<(), InvalidConfigField> {
        let TrimBounds { low, high } = self.percent;
        ConfigField::new("percent.low", low)
            .finite_and("finite and between 0 and 50", |value| {
                (0.0..=50.0).contains(&value)
            })?;
        ConfigField::new("percent.high", high)
            .finite_and("finite and between 0 and 50", |value| {
                (0.0..=50.0).contains(&value)
            })?;
        let total = low + high;
        ConfigField::new("percent.low + percent.high", total).must_be("below 100", total < 100.0)
    }

    /// The samples dropped from each end of `n`, which leave at least `min_survivors` of them, or
    /// all of fewer: each one short of that is given back by the end that drops more, or by both
    /// where they drop alike. Validation holds the shares to 50% each and below 100% together, and
    /// one more on an end whose share floors to none stays below `n` from three up.
    pub(crate) fn counts(self, n: usize, min_survivors: usize) -> EndCounts {
        let of = |percent: f32| {
            let least = usize::from(n >= 3 && percent > 0.0);
            percent::share_of(percent, n).max(least)
        };
        let (mut low, mut high) = (of(self.percent.low), of(self.percent.high));
        let most = n.saturating_sub(min_survivors);
        while low + high > most {
            match low.cmp(&high) {
                Ordering::Less => high -= 1,
                Ordering::Greater => low -= 1,
                Ordering::Equal => (low, high) = (low - 1, high - 1),
            }
        }
        EndCounts { low, high }
    }

    /// The trim, over the whole window: one pass.
    pub(crate) fn narrow(self, pass: &Pass<'_>, _: &mut MethodScratch) -> Narrowing {
        let EndCounts { low, high } = self.counts(pass.window.len(), pass.min_survivors);
        debug_assert!(low + high < pass.window.len());
        Narrowing::Window(Proposal {
            window: pass.window.start + low..pass.window.end - high,
            centre: Spread::median_of_sorted(pass.samples()),
        })
    }
}
