use glam::{DVec2, IVec2};

use crate::registration::distortion::sip::SipModel;
use crate::registration::distortion::sip::sip_order::SipOrder;
use crate::registration::resample::row_poss::RowPoss;
use crate::registration::resample::source_pos::SourcePos;
use crate::registration::resample::{WarpExtent, WarpSizes};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use common::USize2;

/// Every row of an affine model or a homography is the bits `WarpTransform::apply` gives, split
/// by `SourcePos::within`, and positions past the footprint are `None`. A SIP row sums its
/// polynomial in another order and agrees to rounding: the correction reaches `1e-6·180³` ≈ 6 px,
/// so the reordering moves it by a few 1e-15 px, and the f32 fraction, under 1, rounds to half its
/// 6e-8 spacing; 1e-7 holds both.
#[test]
fn a_row_is_what_apply_gives_pixel_by_pixel() {
    let source = USize2::new(300, 200);
    let center = DVec2::new(150.0, 100.0);
    let affine = Transform::similarity(DVec2::new(-12.5, 7.25), 0.03, 1.01);
    let mut reference = Vec::new();
    for y in (0..200).step_by(20) {
        for x in (0..300).step_by(20) {
            reference.push(DVec2::new(f64::from(x), f64::from(y)));
        }
    }
    let target: Vec<DVec2> = reference
        .iter()
        .map(|&r| {
            let d = r - center;
            affine.apply(r + d * 1e-6 * d.length_squared())
        })
        .collect();
    let sip = SipModel {
        order: SipOrder::Three,
        origin: center,
    }
    .fitted_under(&affine, &reference, &target);
    let transforms = [
        WarpTransform::from(affine),
        WarpTransform::from(Transform::homography([
            1.02, 0.01, 30.0, -0.015, 0.98, -4.0, 4e-5, -3e-5,
        ])),
        WarpTransform::with_sip(affine, sip),
    ];
    let sizes = WarpSizes {
        source,
        output: source,
    };
    let mut row = RowPoss::default();
    for transform in &transforms {
        let extent = WarpExtent::of(transform, sizes);
        let mut outside = 0;
        for y in [0, 57, 199] {
            row.fill(y, transform, &extent);
            assert_eq!(row.poss().len(), 300);
            for (x, &pos) in row.poss().iter().enumerate() {
                let exact = transform.apply(DVec2::new(x as f64, y as f64));
                let expected = SourcePos::within(exact, source);
                if transform.sip().is_some() {
                    assert_eq!(pos.is_some(), expected.is_some(), "x = {x}, y = {y}");
                    if let Some(p) = pos {
                        let split = DVec2::new(
                            f64::from(p.cell_x) + f64::from(p.fx),
                            f64::from(p.cell_y) + f64::from(p.fy),
                        );
                        assert!(
                            (split - exact).length() < 1e-7,
                            "x = {x}, y = {y}: {split:?} against {exact:?}"
                        );
                    }
                } else {
                    assert_eq!(pos, expected, "x = {x}, y = {y}");
                }
                outside += usize::from(pos.is_none());
            }
        }
        assert!(outside > 0, "the rows reach past the footprint");
    }
}

/// A correction of `−2e-6·d·|d|²` about the centre of a 200 × 200 source moves a point at distance
/// `d` to `d − 2e-6·d³`, which grows to 272 at `d` = 408 and returns to 0 at 707. Along its middle
/// row the source ends 99.5 past the centre, at `d` = 101.6, and at `d` = 680 the polynomial puts
/// the output 51 past it, on the source again. An output of 1600 columns with the centre in its
/// middle takes the columns about it, and none of the ones the turn gives.
#[test]
fn a_correction_that_turns_back_samples_the_source_once() {
    let source = USize2::new(200, 200);
    let centre = DVec2::splat(100.0);
    let grid: Vec<DVec2> = (0..=20)
        .flat_map(|y| (0..=20).map(move |x| DVec2::new(f64::from(x), f64::from(y)) * 10.0))
        .collect();
    let bent = |p: DVec2| p - (p - centre) * 2e-6 * (p - centre).length_squared();
    let target: Vec<DVec2> = grid.iter().map(|&p| bent(p)).collect();
    let sip = SipModel {
        order: SipOrder::Three,
        origin: centre,
    }
    .fitted_under(&Transform::identity(), &grid, &target);
    let warp = WarpTransform::with_sip(Transform::identity(), sip).onto(IVec2::new(-700, 0));
    let sizes = WarpSizes {
        source,
        output: USize2::new(1600, 200),
    };
    let sampled = |extent: &WarpExtent| -> Vec<usize> {
        let mut row = RowPoss::default();
        row.fill(100, &warp, extent);
        assert_eq!(row.poss().len(), 1600);
        (0..1600).filter(|&x| row.poss()[x].is_some()).collect()
    };
    let whole = sampled(&WarpExtent::whole(sizes));
    assert!(whole.contains(&(800 + 680)), "the polynomial turns back");
    let once = sampled(&WarpExtent::of(&warp, sizes));
    let reached = |x: usize| {
        let d = x as f64 - 800.0;
        d.abs() < 150.0 && (-0.5..199.5).contains(&(100.0 + d - 2e-6 * d * d * d))
    };
    assert_eq!(once, (0..1600).filter(|&x| reached(x)).collect::<Vec<_>>());
}
