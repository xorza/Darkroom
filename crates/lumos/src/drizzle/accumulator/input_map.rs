//! [`InputMap`]: input pixels onto the output grid, and output regions back onto the input.

use std::f64::consts::SQRT_2;

use glam::DVec2;

use crate::drizzle::accumulator::band_scan::Outline;
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::inverse_warp::InverseWarp;

/// How many times its own size a drop may come back onto the reference under a SIP correction. A
/// lens stretches one by a few percent; only beside a fold, where the inverse fails too, is a drop
/// longer.
const SIP_STRETCH_MAX: f64 = 2.0;

#[derive(Debug, Clone, Copy)]
pub(super) struct OutputRect {
    pub(super) min: DVec2,
    pub(super) max: DVec2,
}

impl OutputRect {
    const fn corners(self) -> [DVec2; 4] {
        let Self { min, max } = self;
        [min, DVec2::new(max.x, min.y), max, DVec2::new(min.x, max.y)]
    }

    /// The outline of this rectangle under `to_input`, reaching `reach` beyond, or `None` when it
    /// is unbounded.
    ///
    /// The corner hull bounds the interior only while the map's homogeneous divisor keeps one sign
    /// across the rectangle. The divisor is affine in the coordinates, so a sign change between
    /// corners means the rectangle straddles the vanishing line. Only a homography can do it; every
    /// other model divides by a constant 1.
    fn outline(self, to_input: &Transform, reach: f64) -> Option<Outline> {
        let corners = self.corners();
        let m = to_input.matrix();
        let divisor = |p: DVec2| m[6] * p.x + m[7] * p.y + m[8];
        let first = divisor(corners[0]);
        corners
            .iter()
            .all(|&corner| divisor(corner) * first > 0.0)
            .then(|| Outline {
                vertices: corners.map(|corner| to_input.apply(corner)),
                reach,
            })
    }
}

#[derive(Debug)]
pub(super) enum InputMap {
    Transform {
        to_output: Transform,
        to_input: Transform,
    },
    /// A warp with SIP, boxed since it carries two copies of the polynomial.
    Sip(Box<SipMap>),
}

/// [`InputMap::Sip`]: forward by the warp itself, backward by its Newton inverse, each with the
/// output grid's own map.
#[derive(Debug)]
pub(super) struct SipMap {
    warp: WarpTransform,
    inverse: InverseWarp,
    grid: Transform,
}

impl InputMap {
    /// `grid ∘ warp⁻¹`, the map from input pixels to output pixels.
    pub(super) fn new(warp: &WarpTransform, grid: Transform) -> Self {
        if warp.sip().is_some() {
            return Self::Sip(Box::new(SipMap {
                warp: warp.clone(),
                inverse: warp.inverse(),
                grid,
            }));
        }
        let from_reference = grid.compose(&Transform::translation(-warp.origin().as_dvec2()));
        let to_output = from_reference.compose(&warp.linear().inverse());
        Self::Transform {
            to_output,
            to_input: to_output.inverse(),
        }
    }

    /// Where input point `p` lands on the output grid, or `None` when the SIP inverse does not
    /// converge there.
    #[inline]
    pub(super) fn pos(&self, p: DVec2) -> Option<DVec2> {
        match self {
            Self::Transform { to_output, .. } => Some(to_output.apply(p)),
            Self::Sip(sip) => sip.inverse.pos(p).map(|pos| sip.grid.apply(pos)),
        }
    }

    /// The output rectangle `rect` taken back onto the input, reaching `input_margin` beyond, or
    /// `None` when no outline bounds it and the whole frame has to be scanned.
    ///
    /// Under a SIP correction `c` an input point `t` lands where `t = L(r + c(r))`, so it is `L` of
    /// a point of the rectangle moved by no more than the correction is long there: the rectangle
    /// widened by
    /// [`SipPolynomial::reach_over`](crate::registration::distortion::sip::SipPolynomial::reach_over)
    /// and taken through `L` holds every one, whichever side of a fold its inverse finds. The
    /// corners of a square drop that touches the rectangle can lie outside it, by a diagonal of the
    /// input pixel, so the correction is bounded that much further out.
    pub(super) fn outline(&self, rect: OutputRect, input_margin: f64) -> Option<Outline> {
        match self {
            Self::Transform { to_input, .. } => rect.outline(to_input, input_margin),
            Self::Sip(sip) => {
                let linear = sip.warp.linear();
                let from_grid = sip.grid.inverse();
                let on_reference = rect
                    .corners()
                    .map(|corner| from_grid.apply(corner) + sip.warp.origin().as_dvec2());
                let min = on_reference.into_iter().fold(DVec2::INFINITY, DVec2::min);
                let max = on_reference
                    .into_iter()
                    .fold(DVec2::NEG_INFINITY, DVec2::max);
                let to_reference = linear.jacobian(0.5 * (min + max)).inverse();
                let columns =
                    to_reference.x_axis.length_squared() + to_reference.y_axis.length_squared();
                let drop = DVec2::splat(SIP_STRETCH_MAX * SQRT_2 * columns.sqrt());
                let reach = sip
                    .warp
                    .sip()
                    .expect("a SIP map's warp holds the correction")
                    .reach_over(min - drop, max + drop);
                OutputRect {
                    min: min - reach,
                    max: max + reach,
                }
                .outline(&linear, input_margin)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec2, IVec2};

    use crate::drizzle::accumulator::input_map::InputMap;
    use crate::internals::synthetic::distortion::RadialField;
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;

    /// At scale 2 an output that starts at (−3, 2) of the reference holds each drop 2·(3, −2) =
    /// (6, −4) of its pixels on from where the reference's own grid does, with a SIP correction and
    /// without: the two positions differ by f64 rounding alone, a few 1e-14 of some hundred pixels.
    #[test]
    fn an_origin_moves_every_drop_by_whole_reference_pixels() {
        let transform = Transform::similarity(DVec2::new(3.0, -2.0), 0.02, 1.01);
        let sip = RadialField::new(DVec2::new(50.0, 50.0), 1e-6).correction();
        let grid = Transform::affine([2.0, 0.0, 0.5, 0.0, 2.0, 0.5]);
        for warp in [
            WarpTransform::from(transform),
            WarpTransform::with_sip(transform, sip),
        ] {
            let own = InputMap::new(&warp, grid);
            let moved = InputMap::new(&warp.onto(IVec2::new(-3, 2)), grid);
            for p in [DVec2::ZERO, DVec2::new(40.0, 71.0), DVec2::new(99.0, 12.0)] {
                let step = moved.pos(p).unwrap() - own.pos(p).unwrap();
                assert!((step - DVec2::new(6.0, -4.0)).length() < 1e-11, "{step:?}");
            }
        }
    }
}
