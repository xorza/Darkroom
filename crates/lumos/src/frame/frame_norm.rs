//! [`FrameNorm`]: how a frame's samples map onto the scale its set is combined on.

use arrayvec::ArrayVec;
use common::USize2;
use glam::DVec2;

use crate::image::metadata::sample_domain::DomainMap;

/// How a slot of a frame maps onto the common scale: `gain·sample + background(pos)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SlotNorm {
    pub(crate) gain: f32,
    pub(crate) background: BackgroundMatch,
}

/// What a norm adds to a scaled sample, so the frame's sky lies on the reference's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BackgroundMatch {
    Constant(f32),
    /// The coefficients of `1, u, v, u², uv, v²`, with `u` and `v` a pixel's centre in the frame's
    /// width and height, from −0.5 to 0.5: two skies of one night differ by a gradient that turns.
    Quadratic([f32; 6]),
}

/// A norm along one row: `gain·sample + c₀ + c₁·x + c₂·x²`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct RowNorm {
    gain: f32,
    background: [f32; 3],
}

impl RowNorm {
    #[inline(always)]
    pub(crate) const fn apply(&self, sample: f32, x: f32) -> f32 {
        let [c0, c1, c2] = self.background;
        sample * self.gain + (c0 + x * (c1 + x * c2))
    }
}

/// A norm anywhere on the output: `gain·sample + background(pos)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PointNorm {
    pub(crate) gain: f32,
    /// The coefficients of `1, u, v, u², uv, v²`, as [`BackgroundMatch::Quadratic`] has them.
    terms: [f64; 6],
    /// From pixels to `u` and `v`: `p·scale + first`.
    scale: DVec2,
    first: DVec2,
}

impl PointNorm {
    /// `sample` of the frame at `pos` of the output, a pixel's centre at its indices.
    #[inline(always)]
    pub(crate) fn apply(&self, sample: f32, pos: DVec2) -> f32 {
        sample * self.gain + self.background(pos)
    }

    #[inline(always)]
    pub(crate) fn background(&self, pos: DVec2) -> f32 {
        let [level, du, dv, uu, uv, vv] = self.terms;
        let DVec2 { x: u, y: v } = pos * self.scale + self.first;
        (level + u * (du + uu * u) + v * (dv + uv * u + vv * v)) as f32
    }
}

impl BackgroundMatch {
    /// The coefficients by which every term is `convert`ed, `level` telling the constant one.
    fn map(self, mut convert: impl FnMut(f64, bool) -> f64) -> Self {
        let mut term = |value: f32, level: bool| convert(f64::from(value), level) as f32;
        match self {
            Self::Constant(offset) => Self::Constant(term(offset, true)),
            Self::Quadratic(terms) => {
                let mut idx = 0;
                Self::Quadratic(terms.map(|value| {
                    idx += 1;
                    term(value, idx == 1)
                }))
            }
        }
    }

    /// Its mean over the frame: `u²` and `v²` mean 1/12 over a unit width, the other terms 0.
    pub(crate) fn mean(self) -> f64 {
        match self {
            Self::Constant(offset) => f64::from(offset),
            Self::Quadratic([level, _, _, uu, _, vv]) => {
                f64::from(level) + (f64::from(uu) + f64::from(vv)) / 12.0
            }
        }
    }

    /// The polynomial in `x` of row `y` of a frame of `size`.
    fn row(self, y: usize, size: USize2) -> [f32; 3] {
        match self {
            Self::Constant(offset) => [offset, 0.0, 0.0],
            Self::Quadratic(terms) => {
                let [level, du, dv, uu, uv, vv] = terms.map(f64::from);
                // u = first + step·x
                let step = 1.0 / size.width as f64;
                let first = 0.5 * step - 0.5;
                let v = (y as f64 + 0.5) / size.height as f64 - 0.5;
                let slope = du + uv * v;
                [
                    level + v * (dv + vv * v) + first * (slope + uu * first),
                    step * (slope + 2.0 * uu * first),
                    step * step * uu,
                ]
                .map(|term| term as f32)
            }
        }
    }
}

impl SlotNorm {
    pub(crate) const IDENTITY: Self = Self::constant(1.0, 0.0);

    pub(crate) const fn constant(gain: f32, offset: f32) -> Self {
        Self {
            gain,
            background: BackgroundMatch::Constant(offset),
        }
    }

    pub(crate) fn row(self, y: usize, size: USize2) -> RowNorm {
        RowNorm {
            gain: self.gain,
            background: self.background.row(y, size),
        }
    }

    /// The norm over an output `extent` pixels wide and high, not whole ones where a drizzle's
    /// scale is none.
    pub(crate) fn over(self, extent: DVec2) -> PointNorm {
        let scale = extent.recip();
        PointNorm {
            gain: self.gain,
            terms: match self.background {
                BackgroundMatch::Constant(offset) => [f64::from(offset), 0.0, 0.0, 0.0, 0.0, 0.0],
                BackgroundMatch::Quadratic(terms) => terms.map(f64::from),
            },
            scale,
            first: 0.5 * scale - 0.5,
        }
    }

    /// The norm, then the inverse of `base`'s gain and mean offset, in f64 and rounded once.
    ///
    /// The mean alone, so a set keeps the sky its reference has, which was measured over the whole
    /// output, and not that of `base`, a fit that holds over what its frame shares with it.
    pub(crate) fn rebased(self, base: Self) -> Self {
        let (gain, offset) = (f64::from(base.gain), base.background.mean());
        Self {
            gain: (f64::from(self.gain) / gain) as f32,
            background: self.background.map(|term, level| {
                if level {
                    (term - offset) / gain
                } else {
                    term / gain
                }
            }),
        }
    }

    /// The norm, then `map`.
    pub(crate) fn mapped(self, map: DomainMap) -> Self {
        Self {
            gain: (map.gain * f64::from(self.gain)) as f32,
            background: self.background.map(|term, level| {
                if level {
                    map.gain * term + map.offset
                } else {
                    map.gain * term
                }
            }),
        }
    }
}

/// A frame's normalization, one per [`Slots`](crate::combine::frame_read::slots::Slots) slot.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrameNorm {
    pub(crate) slots: ArrayVec<SlotNorm, 3>,
    pub(crate) source: GainSource,
}

/// What a frame's gains were measured on, the weaker the later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GainSource {
    /// Nothing: the frame every other is fitted to, or one combined as its source states it.
    Stated,
    /// The ratio of two medians.
    Medians,
    /// The fluxes of the stars its registration matched.
    Stars,
    /// Its pixels, for a frame with too few matched stars or no registration.
    Pixels,
    /// Nothing measured it in some slot: 1.
    Assumed,
}

impl FrameNorm {
    /// The norm of a frame of `slots` slots taken as it stands.
    pub(crate) fn identity(slots: usize) -> Self {
        Self {
            slots: (0..slots).map(|_| SlotNorm::IDENTITY).collect(),
            source: GainSource::Stated,
        }
    }
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use glam::DVec2;

    use crate::frame::frame_norm::{BackgroundMatch, SlotNorm};
    use crate::image::metadata::sample_domain::DomainMap;

    /// A row's polynomial is the quadratic at the row's pixel centres. Over 4 × 2 pixels
    /// `u = (x − 1.5)/4` and `v = (y − 0.5)/2`: the terms (1, 2, 3, 4, 5, 6) at `x` = 3, `y` = 1
    /// are `1 + 2·0.375 + 3·0.25 + 4·0.140625 + 5·0.09375 + 6·0.0625` = 3.90625, and at `x` = 0,
    /// `y` = 0 `1 − 0.75 − 0.75 + 0.5625 + 0.46875 + 0.375` = 0.90625. A constant is the same
    /// everywhere, and the gain multiplies the sample alone. A norm read at a point is the row's.
    #[test]
    fn a_row_holds_its_background() {
        let size = USize2::new(4, 2);
        let norm = SlotNorm {
            gain: 2.0,
            background: BackgroundMatch::Quadratic([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
        };
        assert_eq!(norm.row(1, size).apply(0.0, 3.0), 3.90625);
        assert_eq!(norm.row(0, size).apply(0.0, 0.0), 0.90625);
        assert_eq!(norm.row(1, size).apply(10.0, 3.0), 23.90625);
        let extent = DVec2::new(4.0, 2.0);
        let point = norm.over(extent);
        assert_eq!(point.apply(0.0, DVec2::new(3.0, 1.0)), 3.90625);
        assert_eq!(point.apply(0.0, DVec2::new(0.0, 0.0)), 0.90625);
        assert_eq!(point.apply(10.0, DVec2::new(3.0, 1.0)), 23.90625);
        let flat = SlotNorm::constant(2.0, 0.5);
        for (x, y) in [(0.0, 0), (3.0, 1)] {
            assert_eq!(flat.row(y, size).apply(10.0, x), 20.5);
            let pos = DVec2::new(f64::from(x), y as f64);
            assert_eq!(flat.over(extent).apply(10.0, pos), 20.5);
        }
    }

    /// Rebased on a norm of gain 2 and terms (1, 9, 9, 12, 9, 24), whose mean over the frame is
    /// 1 + 36/12 = 4, a norm of gain 6 and terms (10, 2, 4, 6, 8, 10) is gain 3 and
    /// ((10 − 4)/2, 1, 2, 3, 4, 5); a constant norm rebased on itself is the identity. Mapped by
    /// `4·x + 1` every term is four times as large and the level one more.
    #[test]
    fn a_norm_moves_with_its_scale() {
        let quadratic = |gain, terms| SlotNorm {
            gain,
            background: BackgroundMatch::Quadratic(terms),
        };
        let norm = quadratic(6.0, [10.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        let base = quadratic(2.0, [1.0, 9.0, 9.0, 12.0, 9.0, 24.0]);
        assert_eq!(
            norm.rebased(base),
            quadratic(3.0, [3.0, 1.0, 2.0, 3.0, 4.0, 5.0])
        );
        let constant = SlotNorm::constant(3.0, 0.7);
        assert_eq!(constant.rebased(constant), SlotNorm::IDENTITY);
        let map = DomainMap {
            gain: 4.0,
            offset: 1.0,
        };
        assert_eq!(
            norm.mapped(map),
            quadratic(24.0, [41.0, 8.0, 16.0, 24.0, 32.0, 40.0])
        );
        assert_eq!(constant.mapped(map), SlotNorm::constant(12.0, 3.8));
    }
}
