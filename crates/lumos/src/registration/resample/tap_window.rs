//! [`TapWindow`]: the taps of one output pixel that land in the source, and the sums a sample and
//! its quality are made of.
//!
//! A window row is one vector per [`F32_LANES`] taps, zero-padded past the last. Every Isa folds
//! the products in one order, so a sample is the same bits on every CPU.

use crate::image::flags::quality_flags::QualityFlags;
use crate::registration::resample::flagged_sources::{FlaggedSources, Validity};
use crate::registration::resample::warp_kernel::{LANE_IDX, TapAxis};
use common::USize2;
use glam::USizeVec2;
use simd::{F32_LANES, F32x8, Isa, Mask8};

/// One channel of the source, its rows one after another.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourcePlane<'a> {
    pub(crate) pixels: &'a [f32],
    pub(crate) width: usize,
}

/// Weight sums over the taps of a window; a tap weighs `L = wₓ·w_y`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct WindowWeights {
    /// `Σ L`.
    pub(crate) total: f32,
    /// `Σ L²`.
    pub(crate) square: f32,
}

impl WindowWeights {
    /// Whether these taps, normalized by their sum, sample no noisier than one source pixel:
    /// `(Σ L)² ≥ Σ L²` with `Σ L > 0`.
    ///
    /// Normalized convolution is a weighted mean only while its applicability is positive (Knutsson
    /// and Westin 1993); a signed kernel cut down to a few taps can sum to nearly nothing and
    /// amplify the noise without bound. The white-noise variance of a normalized sample is
    /// `Σ L² / (Σ L)²` times a pixel's, so the test admits exactly the windows that do not raise
    /// it. A whole kernel passes at every fraction, so the test only decides the windows the
    /// source edge or a null has cut.
    pub(super) fn well_conditioned(self) -> bool {
        self.total > 0.0 && self.total * self.total >= self.square
    }

    /// Kish's effective sample size `(Σ L)² / Σ L²`, the inverse of the white-noise variance the
    /// normalized weights leave.
    pub(crate) fn confidence(self) -> f32 {
        self.total * self.total / self.square
    }
}

/// One axis's weights summed, and their squares.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AxisSums {
    total: f32,
    square: f32,
}

impl AxisSums {
    fn of(weights: &[f32]) -> Self {
        let mut sums = Self::default();
        for &weight in weights {
            sums.total += weight;
            sums.square += weight * weight;
        }
        sums
    }

    #[inline(always)]
    pub(super) fn of_lanes<V: F32x8>(weights: V) -> Self {
        Self {
            total: weights.reduce_sum(),
            square: (weights * weights).reduce_sum(),
        }
    }

    /// The weight sums of the window whose taps weigh `L = wₓ·w_y`: products of the axes' own.
    pub(crate) fn window(self, y: Self) -> WindowWeights {
        WindowWeights {
            total: self.total * y.total,
            square: self.square * y.square,
        }
    }
}

/// One output pixel's window clipped to the source.
#[derive(Debug)]
pub(crate) struct TapWindow<'a> {
    taps: SourceTaps<'a>,
    wx_padded: &'a [f32],
    whole_x: &'a [f32],
    whole_y: &'a [f32],
}

/// The in-bounds taps of a window: the first, and the weights on each axis.
#[derive(Debug, Clone, Copy)]
pub(super) struct SourceTaps<'a> {
    pub(super) first: USizeVec2,
    pub(super) wx: &'a [f32],
    pub(super) wy: &'a [f32],
}

/// A run of taps on one axis cut to the source: taps `from..to` of the run land in it, the first
/// at source coordinate `first`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Clip {
    pub(super) first: usize,
    pub(super) from: usize,
    pub(super) to: usize,
}

impl Clip {
    /// `None` when none of the `count` taps from `start` lands in `[0, length)`.
    #[inline(always)]
    #[expect(
        clippy::cast_sign_loss,
        reason = "both ends are clamped to the image, so they are non-negative"
    )]
    pub(super) fn of(start: i32, count: usize, length: usize) -> Option<Self> {
        let start = i64::from(start);
        let from = (-start).max(0);
        let to = (length as i64 - start).min(count as i64);
        (from < to).then(|| Self {
            first: (start + from) as usize,
            from: from as usize,
            to: to as usize,
        })
    }
}

impl<'a> TapWindow<'a> {
    /// The window of `x` and `y` in a `size` source; `None` when it misses the source on an axis.
    pub(crate) fn new(x: &'a TapAxis, y: &'a TapAxis, size: USize2) -> Option<Self> {
        let clip_x = Clip::of(x.start, x.weights().len(), size.width)?;
        let clip_y = Clip::of(y.start, y.weights().len(), size.height)?;
        Some(Self {
            taps: SourceTaps {
                first: USizeVec2::new(clip_x.first, clip_y.first),
                wx: &x.weights()[clip_x.from..clip_x.to],
                wy: &y.weights()[clip_y.from..clip_y.to],
            },
            wx_padded: x.padded_from(clip_x.from),
            whole_x: x.weights(),
            whole_y: y.weights(),
        })
    }

    pub(super) const fn taps(&self) -> SourceTaps<'a> {
        self.taps
    }

    /// `Σ |L|` over the whole kernel, the taps outside the source included.
    pub(super) fn whole_magnitude(&self) -> f32 {
        magnitude(self.whole_x) * magnitude(self.whole_y)
    }

    /// The share of the whole kernel's magnitude on the taps in the source: 1 when all are.
    pub(super) fn coverage(&self) -> f32 {
        let inside = magnitude(self.taps.wx) * magnitude(self.taps.wy);
        (inside / self.whole_magnitude()).min(1.0)
    }

    /// The weight sums of the in-bounds taps ([`AxisSums::window`]).
    pub(crate) fn weights(&self) -> WindowWeights {
        AxisSums::of(self.taps.wx).window(AxisSums::of(self.taps.wy))
    }

    #[inline(always)]
    pub(crate) fn total<S: Isa>(&self, isa: S, plane: SourcePlane<'_>) -> f32 {
        let SourceTaps { wx, wy, .. } = self.taps;
        let lanes = RowLanes::first(isa, wx.len().min(F32_LANES));
        let first = lanes.keep().keep(
            isa.load_f32(
                self.wx_padded[..F32_LANES]
                    .try_into()
                    .expect("an axis keeps a vector of slots past its weights"),
            ),
        );
        let mut sum = isa.splat_f32(0.0);
        for (j, &wy) in wy.iter().enumerate() {
            let row = self.row(plane.width, j);
            let mut on_row = lanes.load(isa, plane.pixels, row) * first;
            for start in (F32_LANES..wx.len()).step_by(F32_LANES) {
                let end = (start + F32_LANES).min(wx.len());
                on_row = isa
                    .load_f32_partial(&plane.pixels[row + start..row + end])
                    .mul_add(isa.load_f32_partial(&wx[start..end]), on_row);
            }
            sum = on_row.mul_add(isa.splat_f32(wy), sum);
        }
        sum.reduce_sum()
    }

    /// The carried flags of every tap with nonzero weight.
    pub(super) fn carried(&self, flagged: &FlaggedSources<'_>) -> QualityFlags {
        let weighed = |weights: &'a [f32]| {
            weights
                .iter()
                .enumerate()
                .filter(|&(_, &weight)| weight != 0.0)
                .map(|(tap, _)| tap)
        };
        let mut carried = QualityFlags::default();
        for j in weighed(self.taps.wy) {
            let row = self.row(flagged.width(), j);
            for i in weighed(self.taps.wx) {
                carried = carried.union(flagged.carried_at(row + i));
            }
        }
        carried
    }

    #[inline(always)]
    const fn row(&self, width: usize, j: usize) -> usize {
        (self.taps.first.y + j) * width + self.taps.first.x
    }
}

fn magnitude(weights: &[f32]) -> f32 {
    weights.iter().map(|weight| weight.abs()).sum()
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RowLanes<V: F32x8> {
    keep: V::Mask,
    count: usize,
}

impl<V: F32x8> RowLanes<V> {
    #[inline(always)]
    pub(crate) fn first<S: Isa<F32 = V>>(isa: S, count: usize) -> Self {
        Self {
            keep: isa
                .load_f32(&LANE_IDX)
                .lanes_lt(isa.splat_f32(count as f32)),
            count,
        }
    }

    /// The first vector of the row starting at `row` in `pixels`: one whole load with the lanes
    /// past the window cleared, or a partial one at the end of the plane.
    #[inline(always)]
    pub(crate) fn load<S: Isa<F32 = V>>(self, isa: S, pixels: &[f32], row: usize) -> V {
        match pixels.get(row..row + F32_LANES) {
            Some(whole) => self
                .keep
                .keep(isa.load_f32(whole.try_into().expect("a slice of a vector's length"))),
            None => isa.load_f32_partial(&pixels[row..row + self.count]),
        }
    }

    /// Which of the window's lanes hold a measurement in the row starting at `row`.
    #[inline(always)]
    pub(super) fn valid<S: Isa<F32 = V>>(
        self,
        isa: S,
        validity: Validity<'_>,
        row: usize,
    ) -> V::Mask {
        validity.lanes(isa, row, self.count)
    }

    pub(crate) const fn keep(self) -> V::Mask {
        self.keep
    }
}
