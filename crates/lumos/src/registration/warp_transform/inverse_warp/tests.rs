use glam::DVec2;

use crate::internals::synthetic::distortion::RadialField;
use crate::registration::distortion::sip::SipPolynomial;
use crate::registration::distortion::sip::sip_order::SipOrder;
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::inverse_warp::NEWTON_TOLERANCE_PX;

/// Back through the inverse lands where the forward warp started, to the Newton tolerance; without
/// SIP it is `T⁻¹` exactly.
#[test]
fn the_inverse_undoes_the_forward_warp() {
    let transform = Transform::similarity(DVec2::new(12.0, -7.0), 0.3, 1.05);
    let barrel = RadialField::new(DVec2::ZERO, 1e-6).correction();
    let warp = WarpTransform::with_sip(transform, barrel);
    let inverse = warp.inverse();
    for r in [
        DVec2::ZERO,
        DVec2::new(150.0, -90.0),
        DVec2::new(-180.0, 175.0),
    ] {
        let pos = inverse.pos(warp.apply(r)).unwrap();
        assert!(
            (pos - r).length() < NEWTON_TOLERANCE_PX,
            "{r:?} came back as {pos:?}"
        );
    }

    let plain = WarpTransform::from(transform).inverse();
    let t = DVec2::new(33.0, 44.0);
    assert_eq!(plain.pos(t), Some(transform.inverse().apply(t)));
}

/// Past a fold the correction has no inverse, and the iteration says so rather than returning
/// where it stopped. `c(x) = −0.01·x²` along x makes `x + c(x)` peak at 25 (at x = 50), so a
/// target at x = 30 has no preimage; one at x = 10 has `x = (1 − √0.6) / 0.02` ≈ 11.27.
#[test]
fn a_point_past_a_fold_does_not_invert() {
    let folding = SipPolynomial::of_terms(
        DVec2::ZERO,
        SipOrder::Two,
        &[((2, 0), DVec2::new(-0.01, 0.0))],
    );
    let warp = WarpTransform::with_sip(Transform::identity(), folding);
    let inverse = warp.inverse();
    assert!(inverse.pos(DVec2::new(30.0, 0.0)).is_none());
    let inside = inverse.pos(DVec2::new(10.0, 5.0)).unwrap();
    let expected = (1.0 - 0.6f64.sqrt()) / 0.02;
    assert!((inside.x - expected).abs() < 1e-6, "{inside:?}");
    assert!((inside.y - 5.0).abs() < 1e-6, "{inside:?}");
}
