//! [`Framing`]: which part of the sky a master shows, and the frame that gives it.

use common::{IntrospectEnum, USize2};
use glam::{I64Vec2, IVec2};

use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::warp_footprint::{RowSpan, WarpFootprint};

/// Which part of the sky a registered stack's master shows, on the pixel grid of its reference.
///
/// `type_id` is this enum's identity to an introspecting consumer, which stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, IntrospectEnum)]
#[config(type_id = "b755e82a-2328-4ee7-8158-97c5fe3ba90e", name = "Framing")]
pub enum Framing {
    /// The reference's own frame.
    #[default]
    Reference,
    /// The largest rectangle every stacked light covers.
    Common,
    /// The box around every stacked light, cut at one reference frame beyond each side.
    Union,
}

/// The master's place on the reference's pixel grid: whole pixels, so a light that lies on the grid
/// is copied and not resampled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OutputFrame {
    pub(super) origin: IVec2,
    pub(super) size: USize2,
}

/// The pixels of a grid from `low` through `high`, either side of its origin.
#[derive(Debug, Clone, Copy)]
struct PixelBox {
    low: I64Vec2,
    high: I64Vec2,
}

impl OutputFrame {
    /// The frame of the reference itself, of `size`.
    pub(super) const fn reference(size: USize2) -> Self {
        Self {
            origin: IVec2::ZERO,
            size,
        }
    }
}

impl Framing {
    /// The frame of a master of lights of `light`, each under its warp of `warps` from the grid of
    /// a reference of `reference`; `None` where it would hold no pixel.
    pub(super) fn output(
        self,
        reference: USize2,
        warps: &[&WarpTransform],
        light: USize2,
    ) -> Option<OutputFrame> {
        let footprints = || warps.iter().map(|warp| WarpFootprint::of(warp, light));
        let around = PixelBox::around(reference);
        let framed = match self {
            Self::Reference => return Some(OutputFrame::reference(reference)),
            Self::Common => {
                let mut lights = footprints().map(|footprint| footprint.rows());
                let mut shared = lights.next()?;
                for rows in lights {
                    shared = overlap(&shared, &rows);
                }
                largest(&shared)?
            }
            Self::Union => footprints()
                .filter_map(|footprint| footprint.bounds())
                .map(|[low, high]| PixelBox {
                    low: low.ceil().as_i64vec2(),
                    high: high.floor().as_i64vec2(),
                })
                .reduce(|a, b| PixelBox {
                    low: a.low.min(b.low),
                    high: a.high.max(b.high),
                })?,
        };
        framed.within(around)?.frame()
    }
}

impl PixelBox {
    /// A `reference` frame and one more of its size beyond each side.
    #[expect(
        clippy::cast_possible_wrap,
        reason = "a frame's sides are far below i64::MAX"
    )]
    fn around(reference: USize2) -> Self {
        let size = I64Vec2::new(reference.width as i64, reference.height as i64);
        Self {
            low: -size,
            high: 2 * size - 1,
        }
    }

    fn within(self, bounds: Self) -> Option<Self> {
        let cut = Self {
            low: self.low.max(bounds.low),
            high: self.high.min(bounds.high),
        };
        (cut.low.cmple(cut.high).all()).then_some(cut)
    }

    fn frame(self) -> Option<OutputFrame> {
        let size = self.high - self.low + 1;
        Some(OutputFrame {
            origin: IVec2::new(self.low.x.try_into().ok()?, self.low.y.try_into().ok()?),
            size: USize2::new(size.x.try_into().ok()?, size.y.try_into().ok()?),
        })
    }
}

/// The pixels both `a` and `b` hold, each in ascending rows.
fn overlap(a: &[RowSpan], b: &[RowSpan]) -> Vec<RowSpan> {
    let mut b = b.iter().peekable();
    a.iter()
        .filter_map(|span| {
            while b.next_if(|other| other.row < span.row).is_some() {}
            let other = b.next_if(|other| other.row == span.row)?;
            let shared = RowSpan {
                row: span.row,
                first: span.first.max(other.first),
                last: span.last.min(other.last),
            };
            (shared.first <= shared.last).then_some(shared)
        })
        .collect()
}

/// The rectangle of the most pixels inside `rows`, the topmost of equals. From each row down, the
/// search ends where the rows left at the width reached could not hold more.
fn largest(rows: &[RowSpan]) -> Option<PixelBox> {
    let mut best: Option<PixelBox> = None;
    let mut most = 0;
    for (at, top) in rows.iter().enumerate() {
        let (mut first, mut last) = (i64::MIN, i64::MAX);
        for (span, row) in rows[at..].iter().zip(top.row..) {
            if span.row != row {
                break;
            }
            first = first.max(span.first);
            last = last.min(span.last);
            let width = last - first + 1;
            let rows_left = rows.last().map_or(0, |end| end.row - top.row + 1);
            if width <= 0 || width * rows_left <= most {
                break;
            }
            let pixels = width * (row - top.row + 1);
            if pixels > most {
                most = pixels;
                best = Some(PixelBox {
                    low: I64Vec2::new(first, top.row),
                    high: I64Vec2::new(last, row),
                });
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_4;

    use common::USize2;
    use glam::DVec2;

    use crate::pipeline::framing::{Framing, OutputFrame};
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;

    const SIZE: USize2 = USize2::new(100, 80);

    fn framed(framing: Framing, transforms: &[Transform]) -> Option<OutputFrame> {
        let warps: Vec<WarpTransform> = transforms.iter().copied().map(Into::into).collect();
        framing.output(SIZE, &warps.iter().collect::<Vec<_>>(), SIZE)
    }

    fn at(origin: (i32, i32), size: (usize, usize)) -> OutputFrame {
        OutputFrame {
            origin: origin.into(),
            size: size.into(),
        }
    }

    /// Lights that sample the reference's pixel p at p, p + (10, 0) and p + (0, −6) cover columns 0
    /// to 99, −10 to 89 and 0 to 99, and rows 0 to 79, 0 to 79 and 6 to 85: together columns −10 to
    /// 99 of rows 0 to 85, in common columns 0 to 89 of rows 6 to 79. A fit's error of a hundredth
    /// of a pixel moves neither.
    #[test]
    fn a_framing_holds_what_any_or_every_light_covers() {
        for error in [0.0, 0.01, -0.01] {
            let shifts = [(0.0, 0.0), (10.0, 0.0), (0.0, -6.0)].map(|(x, y)| {
                Transform::translation(DVec2::new(x, y) + if x == y { 0.0 } else { error })
            });
            assert_eq!(
                framed(Framing::Reference, &shifts),
                Some(at((0, 0), (100, 80)))
            );
            assert_eq!(framed(Framing::Common, &shifts), Some(at((0, 6), (90, 74))));
            assert_eq!(
                framed(Framing::Union, &shifts),
                Some(at((-10, 0), (110, 86)))
            );
        }
    }

    /// A light five times the reference's size about its centre would frame 500 × 400: the union is
    /// cut at a reference frame beyond each side, and what the two share is the reference. Lights
    /// that share a corner's rows and no column share nothing, nor does one alone past the cut.
    #[test]
    fn a_union_is_cut_and_a_common_part_may_be_none() {
        let centre = DVec2::new(49.5, 39.5);
        let wide = Transform::affine([0.2, 0.0, 0.8 * centre.x, 0.0, 0.2, 0.8 * centre.y]);
        let lights = [Transform::identity(), wide];
        assert_eq!(
            framed(Framing::Union, &lights),
            Some(at((-100, -80), (300, 240)))
        );
        assert_eq!(
            framed(Framing::Common, &lights),
            Some(at((0, 0), (100, 80)))
        );

        let apart = [60.0, -60.0].map(|x| Transform::translation(DVec2::new(x, 0.0)));
        assert_eq!(framed(Framing::Common, &apart), None);
        assert_eq!(
            framed(Framing::Union, &apart),
            Some(at((-60, 0), (220, 80)))
        );
        let far = [Transform::translation(DVec2::new(900.0, 0.0))];
        assert_eq!(framed(Framing::Union, &far), None);
    }

    /// What a square frame shares with itself turned by an eighth about its centre is an octagon,
    /// the frame cut by the diamond |x| + |y| ≤ 100/√2 = 70.71 about it. The outer pixel centres of
    /// `2k × 2m` pixels lie at k − ½ and m − ½, so k + m ≤ 71.71: the most pixels are 70 × 72 or
    /// 72 × 70, k of 35 and 36, of which the second begins a row later.
    #[test]
    fn the_common_part_of_turned_lights_is_the_largest_rectangle() {
        let side = USize2::new(100, 100);
        let turned = WarpTransform::from(Transform::rotation_around(DVec2::splat(49.5), FRAC_PI_4));
        let upright = WarpTransform::from(Transform::identity());
        let output = Framing::Common
            .output(side, &[&upright, &turned], side)
            .unwrap();
        assert_eq!(output, at((15, 14), (70, 72)));
    }
}
