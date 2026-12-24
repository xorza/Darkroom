//! The band a tie paints over its strands: a halo of the canvas colour, the band and its head,
//! and on a selected tie the selection ring and the knob that turns it.

use common::Libm;
use std::f32::consts::{FRAC_PI_2, PI};

use glam::Vec2;
use palantir::{LineCap, Rect, RgbaF32, Shape, Size, Stroke, Ui};

use crate::gui::pane::graph_ui::scene::tie_layout::{Band, SLOT_SPACING};
use crate::gui::theme::Theme;

/// The band's shape, as an icon's artwork is its own; its strokes are the theme's `stroke.fine`.
/// `BAND_OVERHANG` is the length past the outer two strands, half at each end.
const BAND_OVERHANG: f32 = 12.0;
const BAND_WIDTH: f32 = 7.0;
/// The head, at the band's `+axis` end: its length along the band and its width across it.
const HEAD_LENGTH: f32 = 11.0;
const HEAD_WIDTH: f32 = 12.0;
const HEAD_OVERLAP: f32 = 2.0;
/// The selection ring's half-height, its reach past the band's far end and past the head.
const RING_RADIUS: f32 = 9.0;
const RING_PAST_END: f32 = 5.0;
const RING_PAST_HEAD: f32 = 5.0;
/// The knob's distance from the head's outer edge, and its radius.
const KNOB_REACH: f32 = 15.0;
const KNOB_RADIUS: f32 = 5.0;

/// The extra reach of a band's hover and press target past the band and its head.
const HIT_MARGIN: f32 = 4.0;
/// The knob's press target radius, wider than the knob it paints.
pub(crate) const KNOB_HIT_RADIUS: f32 = 11.0;

/// How one band paints this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BandLook {
    pub(crate) ink: BandInk,
    pub(crate) selected: bool,
    pub(crate) pinned: bool,
}

/// The ink of a band and its head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BandInk {
    Rest,
    Lit,
    Crossed,
    /// Where a tie line in flight will put a new tie: low strength, with no halo over the wires.
    Preview,
}

/// One band's axes on the canvas: local `x` along the band axis, `y` along the strands, from the
/// tie's center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BandAxes {
    center: Vec2,
    axis: Vec2,
    dir: Vec2,
    half: f32,
}

impl BandAxes {
    pub(crate) fn of(band: &Band) -> Self {
        debug_assert!(band.strand_count() > 0, "a band with axes places a strand");
        let span = (band.strand_count() - 1) as f32 * SLOT_SPACING;
        Self {
            center: band.center,
            axis: band.axis,
            dir: band.dir,
            half: f32::midpoint(span, BAND_OVERHANG),
        }
    }

    fn at(self, x: f32, y: f32) -> Vec2 {
        self.center + self.axis * x + self.dir * y
    }

    /// A square around everything the band paints at any angle: the knob's rim, `rim` wide.
    pub(crate) fn bounds(self, rim: f32) -> Rect {
        let reach = self.knob_x() + KNOB_RADIUS + rim * 0.5;
        Rect::from_center_size(self.center, Size::from(2.0 * reach))
    }

    /// The axes of a band not placed yet, square to strands along unit `dir`.
    pub(crate) fn preview(center: Vec2, dir: Vec2, strand_count: u32) -> Self {
        debug_assert!(strand_count > 0, "a band previews a strand");
        let span = (strand_count - 1) as f32 * SLOT_SPACING;
        Self {
            center,
            axis: dir.perp(),
            dir,
            half: f32::midpoint(span, BAND_OVERHANG),
        }
    }

    /// The band from its far end to the head's outer edge: what a tie line crosses to cross the
    /// tie.
    pub(crate) fn reach(self) -> [Vec2; 2] {
        [
            self.at(-self.half, 0.0),
            self.at(self.half - HEAD_OVERLAP + HEAD_LENGTH, 0.0),
        ]
    }

    /// The tie's hover and press target: upright squares along its reach, each the head and a margin
    /// wide, centered at most half their side apart, both ends of the reach among the centers. A
    /// band at a slant is covered past its own width, and bare canvas beside it at most to a
    /// square's corner; one box around the band would cover several times its area. Their count
    /// depends on the strands alone, so a tile keeps its id while the band turns.
    #[expect(clippy::cast_sign_loss, reason = "a band's length is not negative")]
    pub(crate) fn hit_tiles(self) -> impl ExactSizeIterator<Item = Rect> {
        let grow = HEAD_WIDTH * 0.5 + HIT_MARGIN;
        let length = 2.0 * self.half - HEAD_OVERLAP + HEAD_LENGTH;
        let count = (length / grow).ceil() as usize + 1;
        (0..count).map(move |idx| {
            let x = length * (idx as f32 / (count - 1) as f32) - self.half;
            Rect::from_center_size(self.at(x, 0.0), Size::from(2.0 * grow))
        })
    }

    pub(crate) fn knob_center(self) -> Vec2 {
        self.at(self.knob_x(), 0.0)
    }

    fn head_x(self) -> f32 {
        self.half - HEAD_OVERLAP + HEAD_LENGTH * 0.5
    }

    fn knob_x(self) -> f32 {
        self.half - HEAD_OVERLAP + HEAD_LENGTH + KNOB_REACH
    }

    /// Paints the band in the theme's tie inks, the marks at `stroke.fine` so a selected tie draws
    /// at one weight.
    pub(crate) fn paint(self, ui: &mut Ui, theme: &Theme, look: BandLook) {
        let line = theme.stroke.fine;
        let theme = &theme.tie;
        let ink = match look.ink {
            BandInk::Rest => theme.band,
            BandInk::Lit => theme.band_lit,
            BandInk::Crossed => theme.ring,
            BandInk::Preview => theme.band_preview,
        };
        let halo = (look.ink != BandInk::Preview).then_some(theme.halo);
        let cap = BAND_WIDTH * 0.5;
        let band = [
            self.at(-self.half + cap, 0.0),
            self.at(self.half - cap, 0.0),
        ];
        if let Some(halo) = halo {
            self.line(ui, band, halo, BAND_WIDTH + line * 2.0);
        }
        self.line(ui, band, ink, BAND_WIDTH);
        let across = (HEAD_WIDTH - HEAD_LENGTH) * 0.5;
        let head = [
            self.at(self.head_x(), -across),
            self.at(self.head_x(), across),
        ];
        if let Some(halo) = halo {
            self.line(ui, head, halo, HEAD_LENGTH + line * 2.0);
        }
        self.line(ui, head, ink, HEAD_LENGTH);
        if look.selected {
            let ring = Stroke::new(theme.ring, line);
            self.ring(ui, ring);
            self.knob(ui, ring, theme.halo, look.pinned.then_some(theme.pinned));
        }
    }

    fn line(self, ui: &mut Ui, [a, b]: [Vec2; 2], color: RgbaF32, width: f32) {
        ui.add_shape(
            Shape::line(a, b),
            Stroke::new(color, width).with_cap(LineCap::Round),
        );
    }

    fn ring(self, ui: &mut Ui, stroke: Stroke) {
        let left = -self.half - RING_PAST_END + RING_RADIUS;
        let right = self.half - HEAD_OVERLAP + HEAD_LENGTH + RING_PAST_HEAD - RING_RADIUS;
        for y in [-RING_RADIUS, RING_RADIUS] {
            ui.add_shape(Shape::line(self.at(left, y), self.at(right, y)), stroke);
        }
        let axis_angle = self.axis.y.libm_atan2(self.axis.x);
        for (x, start_angle) in [
            (right, axis_angle - FRAC_PI_2),
            (left, axis_angle + FRAC_PI_2),
        ] {
            ui.add_shape(
                Shape::arc(start_angle, PI).at(Rect::from_center_size(
                    self.at(x, 0.0),
                    Size::from(2.0 * RING_RADIUS),
                )),
                stroke,
            );
        }
    }

    /// The stem from the ring to the knob, and the knob: hollow for an angle the band takes
    /// itself, filled with `pinned` for a pinned one.
    fn knob(self, ui: &mut Ui, ring: Stroke, halo: RgbaF32, pinned: Option<RgbaF32>) {
        let ring_end = self.half - HEAD_OVERLAP + HEAD_LENGTH + RING_PAST_HEAD;
        let center = self.knob_center();
        ui.add_shape(Shape::line(self.at(ring_end, 0.0), center), ring);
        let (fill, rim) = match pinned {
            Some(fill) => (fill, halo),
            None => (halo, ring.color),
        };
        let knob = Shape::circle().at(Rect::from_center_size(
            center,
            Size::from(2.0 * KNOB_RADIUS),
        ));
        ui.add_shape(knob, fill);
        ui.add_shape(knob, Stroke::new(rim, ring.width));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten strands span 9 · 9 = 81, so the band runs 93 and its reach 93 − 2 + 11 = 102: 11 steps
    /// of at most 10 put 12 squares of side 20 on it, the outer two on its ends, as many at a slant
    /// as upright. One strand reaches 12 + 9 = 21, in 3 steps.
    #[test]
    fn the_hit_tiles_run_along_the_reach() {
        for dir in [Vec2::X, Vec2::new(0.6, 0.8)] {
            for (strands, count) in [(10, 12), (1, 4)] {
                let axes = BandAxes::preview(Vec2::new(300.0, 200.0), dir, strands);
                let tiles: Vec<Rect> = axes.hit_tiles().collect();
                assert_eq!(tiles.len(), count);
                assert!(tiles.iter().all(|tile| tile.size == Size::from(20.0)));
                let [from, to] = axes.reach();
                // Within f32 rounding of a point near 300.
                assert!(tiles[0].center().distance(from) < 1e-3);
                assert!(tiles[count - 1].center().distance(to) < 1e-3);
            }
        }
    }
}
