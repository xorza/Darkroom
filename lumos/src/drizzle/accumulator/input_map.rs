//! [`InputMap`]: input pixels onto the output grid, and output regions back onto the input.

use glam::DVec2;

use crate::drizzle::accumulator::band_scan::{Corners, Outline};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::inverse_warp::InverseWarp;

/// Output pixels between boundary samples when a SIP band's outline is taken back to the input.
///
/// A SIP edge bends away from the chord between two samples by at most `stride²/8·|∂²W|`, and a
/// fitted field's second derivative is far under 1e-2 per pixel, so at this stride the bend is
/// under 0.1 input pixel, inside the extra pixel the outline adds for it.
const SIP_BOUNDARY_STRIDE: usize = 8;

#[derive(Debug, Clone, Copy)]
pub(super) struct OutputRect {
    pub(super) min: DVec2,
    pub(super) max: DVec2,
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
    #[expect(
        clippy::cast_sign_loss,
        reason = "an output rectangle's width and height are non-negative, and an empty one saturates to 0"
    )]
    pub(super) fn outline(&self, rect: OutputRect, input_margin: f64) -> Option<Outline> {
        let OutputRect {
            min: DVec2 { x: left, y: low },
            max: DVec2 { x: right, y: high },
        } = rect;
        match self {
            Self::Transform { to_input, .. } => {
                let corners = [
                    DVec2::new(left, low),
                    DVec2::new(right, low),
                    DVec2::new(right, high),
                    DVec2::new(left, high),
                ];
                // The corner hull bounds the interior only while the inverse's homogeneous divisor
                // keeps one sign across the rectangle. The divisor is affine in the output
                // coordinates, so a sign change between corners means the rectangle straddles the
                // vanishing line, where the mapped region is unbounded. Only a homography can do
                // it; every other model divides by a constant 1.
                let m = to_input.matrix();
                let divisor = |p: DVec2| m[6] * p.x + m[7] * p.y + m[8];
                let reference = divisor(corners[0]);
                if !corners
                    .iter()
                    .all(|&corner| divisor(corner) * reference > 0.0)
                {
                    return None;
                }
                Some(Outline::Corners(Corners {
                    vertices: corners.map(|corner| to_input.apply(corner)),
                    reach: input_margin,
                }))
            }
            Self::Sip(sip) => {
                // A non-linear map bends straight edges, so the outline is sampled and one input
                // pixel is added for the bend between samples (see `SIP_BOUNDARY_STRIDE`). The
                // image of a region's boundary bounds the image of the region for any map without
                // folds, which a converging inverse guarantees here.
                let from_grid = sip.grid.inverse();
                let back = |p: DVec2| sip.warp.apply(from_grid.apply(p));
                let along = |extent: f64| {
                    (0..=extent.ceil() as usize)
                        .step_by(SIP_BOUNDARY_STRIDE)
                        .map(move |offset| (offset as f64).min(extent))
                        .chain([extent])
                };
                let (width, height) = (right - left, high - low);
                let bottom = along(width).map(|dx| DVec2::new(left + dx, low));
                let right_edge = along(height).map(|dy| DVec2::new(right, low + dy));
                let top = along(width).map(|dx| DVec2::new(right - dx, high));
                let left_edge = along(height).map(|dy| DVec2::new(left, high - dy));
                let reach = input_margin + 1.0;
                let [first, last] = bottom
                    .chain(right_edge)
                    .chain(top)
                    .chain(left_edge)
                    .map(back)
                    .fold(
                        [f64::INFINITY, f64::NEG_INFINITY],
                        |[first, last], vertex| [first.min(vertex.y), last.max(vertex.y)],
                    );
                Some(Outline::Rows([first - reach, last + reach]))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec2, IVec2};

    use crate::drizzle::accumulator::input_map::InputMap;
    use crate::internals::synthetic::distortion::{Grid, RadialField, RadialPairs};
    use crate::registration::distortion::sip::SipModel;
    use crate::registration::distortion::sip::sip_order::SipOrder;
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;

    /// At scale 2 an output that starts at (−3, 2) of the reference holds each drop 2·(3, −2) =
    /// (6, −4) of its pixels on from where the reference's own grid does, with a SIP correction and
    /// without: the two positions differ by f64 rounding alone, a few 1e-14 of some hundred pixels.
    #[test]
    fn an_origin_moves_every_drop_by_whole_reference_pixels() {
        let transform = Transform::similarity(DVec2::new(3.0, -2.0), 0.02, 1.01);
        let field = RadialField {
            transform,
            ..RadialField::new(DVec2::new(50.0, 50.0), 1e-6)
        };
        let RadialPairs { reference, target } = field.pairs(Grid {
            start: 5,
            step: 10,
            extent: 95,
        });
        let sip = SipModel {
            order: SipOrder::Three,
            origin: field.centre,
        }
        .fitted_under(&transform, &reference, &target);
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
