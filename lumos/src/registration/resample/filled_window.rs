//! [`FilledWindow`]: one output pixel's window with a flagged pixel under it.

use glam::USizeVec2;
use simd::{F32_LANES, F32x8, Isa, Mask8};

use crate::image::flags::quality_flags::QualityFlags;
use crate::registration::resample::flagged_sources::{FlaggedSources, Validity};
use crate::registration::resample::source_image::SourcePlane;
use crate::registration::resample::tap_window::{TapWindow, WindowWeights};

/// How far along an axis an excluded tap takes its value from.
const FILL_REACH: usize = 2;

/// The neighbours an excluded tap takes its value from along an axis.
const NEIGHBOURS: [isize; 4] = [-2, -1, 1, 2];

/// What an excluded tap takes from each of its [`NEIGHBOURS`]: the cubic through the four, read at
/// their middle.
const CUBIC: [f32; 4] = [-1.0 / 6.0, 4.0 / 6.0, 4.0 / 6.0, -1.0 / 6.0];

/// [`CUBIC`] where only the nearest two hold data: their mean.
const MEAN: [f32; 4] = [0.0, 0.5, 0.5, 0.0];

/// One pixel's two-dimensional weights with each excluded tap's moved onto its neighbours.
///
/// Dropping a tap and normalizing the rest reads its pixel as their weighted mean, which beside a
/// star is off by percents of the peak. An excluded tap instead takes the value its neighbours
/// interpolate, along each axis whose nearest two hold data, averaged over those axes; with neither
/// axis it is dropped. Kept from pixel to pixel, as a stretched kernel has no fixed width.
#[derive(Debug, Default)]
pub(super) struct FilledWindow {
    first: USizeVec2,
    size: USizeVec2,
    /// Row by row, each padded with zeros to a whole number of vectors. An excluded pixel's weight
    /// is zero.
    weights: Vec<f32>,
    sums: WindowWeights,
    coverage: f32,
}

impl FilledWindow {
    #[inline(always)]
    pub(super) fn fill<S: Isa>(&mut self, isa: S, window: &TapWindow<'_>, validity: Validity<'_>) {
        let taps = window.taps();
        let source = USizeVec2::new(validity.size.width, validity.size.height);
        let reach = USizeVec2::splat(FILL_REACH);
        self.first = taps.first.saturating_sub(reach);
        let end = (taps.first + USizeVec2::new(taps.wx.len(), taps.wy.len()) + reach).min(source);
        self.size = end - self.first;
        let stride = self.stride();
        self.weights.clear();
        self.weights.resize(stride * self.size.y, 0.0);

        let mut measured = 0.0;
        for (y, &wy) in (taps.first.y..).zip(taps.wy) {
            for (x, &wx) in (taps.first.x..).zip(taps.wx) {
                let weight = wx * wy;
                let source_idx = y * source.x + x;
                let idx = (y - self.first.y) * stride + x - self.first.x;
                if validity.holds(source_idx) {
                    self.weights[idx] += weight;
                    measured += weight.abs();
                    continue;
                }
                let along_x = AxisFill {
                    pos: x,
                    length: source.x,
                    source_idx,
                    source_step: 1,
                }
                .shares(validity);
                let along_y = AxisFill {
                    pos: y,
                    length: source.y,
                    source_idx,
                    source_step: source.x,
                }
                .shares(validity);
                let weight = if along_x.is_some() && along_y.is_some() {
                    0.5 * weight
                } else {
                    weight
                };
                for (shares, step) in [(along_x, 1), (along_y, stride)] {
                    let Some(shares) = shares else { continue };
                    for (offset, share) in NEIGHBOURS.into_iter().zip(shares) {
                        if share != 0.0 {
                            let to = idx.wrapping_add_signed(offset * step as isize);
                            self.weights[to] += weight * share;
                        }
                    }
                }
            }
        }

        let mut total = isa.splat_f32(0.0);
        let mut square = total;
        for lanes in self.weights.as_chunks::<F32_LANES>().0 {
            let weights = isa.load_f32(lanes);
            total = total + weights;
            square = weights.mul_add(weights, square);
        }
        self.sums = WindowWeights {
            total: total.reduce_sum(),
            square: square.reduce_sum(),
        };
        self.coverage = (measured / window.whole_magnitude()).min(1.0);
    }

    pub(super) const fn weights(&self) -> WindowWeights {
        self.sums
    }

    /// The share of the whole kernel's magnitude on pixels that hold data; what a filled tap takes
    /// from its neighbours is no measurement of it.
    pub(super) const fn coverage(&self) -> f32 {
        self.coverage
    }

    #[inline(always)]
    pub(super) fn total<S: Isa>(&self, isa: S, plane: SourcePlane<'_>) -> f32 {
        let zero = isa.splat_f32(0.0);
        let mut sum = zero;
        for (y, row) in self.weights.chunks_exact(self.stride()).enumerate() {
            let start = (self.first.y + y) * plane.width + self.first.x;
            for (chunk, lanes) in row.as_chunks::<F32_LANES>().0.iter().enumerate() {
                let offset = chunk * F32_LANES;
                let idx = start + offset;
                let weights = isa.load_f32(lanes);
                let values = match plane.pixels.get(idx..idx + F32_LANES) {
                    Some(whole) => {
                        isa.load_f32(whole.try_into().expect("a slice of a vector's length"))
                    }
                    None => isa.load_f32_partial(&plane.pixels[idx..start + self.size.x]),
                };
                // Selected, not multiplied: a NaN at a weight of zero would reach the sum.
                let weighed = weights.abs().lanes_gt(zero).keep(values);
                sum = weighed.mul_add(weights, sum);
            }
        }
        sum.reduce_sum()
    }

    /// The carried flags of every source pixel with weight here, the neighbours an excluded tap
    /// was filled from among them.
    pub(super) fn carried(&self, flagged: &FlaggedSources<'_>) -> QualityFlags {
        let mut carried = QualityFlags::default();
        for (y, row) in self.weights.chunks_exact(self.stride()).enumerate() {
            let start = (self.first.y + y) * flagged.width() + self.first.x;
            for (idx, &weight) in (start..).zip(&row[..self.size.x]) {
                if weight != 0.0 {
                    carried = carried.union(flagged.carried_at(idx));
                }
            }
        }
        carried
    }

    const fn stride(&self) -> usize {
        self.size.x.next_multiple_of(F32_LANES)
    }
}

/// One axis through an excluded source pixel.
#[derive(Debug, Clone, Copy)]
struct AxisFill {
    pos: usize,
    length: usize,
    source_idx: usize,
    source_step: usize,
}

impl AxisFill {
    /// What the pixel takes from each of its [`NEIGHBOURS`]; `None` when one of the nearest two
    /// holds no data.
    fn shares(self, validity: Validity<'_>) -> Option<[f32; 4]> {
        let [before_last, before, after, after_last] = NEIGHBOURS.map(|offset| {
            self.pos
                .checked_add_signed(offset)
                .is_some_and(|pos| pos < self.length)
                && validity.holds(
                    self.source_idx
                        .wrapping_add_signed(offset * self.source_step as isize),
                )
        });
        if !(before && after) {
            return None;
        }
        Some(if before_last && after_last {
            CUBIC
        } else {
            MEAN
        })
    }
}
