//! Every tier against the scalar curve.

use crate::image::rgb::Rgb;
use crate::image_ops::stretch::simd::{ToneColorPreserve, TonePlane, VectorTone};
use crate::image_ops::stretch::test_internals::{ToneCurve, color_preserve_pixel};
use crate::image_ops::stretch::{
    AsinhCurve, BlackPoint, GhsCurve, GhsShape, IdentityCurve, MtfCurve,
};
use crate::internals::simd_check::{SWEEP_WIDTHS, ScalarSimd, assert_simd_matches_scalar};
use simd::IsaTier;

impl<T: ToneCurve> TonePlane<'_, T> {
    fn run_scalar(self) {
        for value in self.plane {
            *value = self.curve.eval(self.black.rescale(*value));
        }
    }
}

impl<T: ToneCurve> ToneColorPreserve<'_, T> {
    fn run_scalar(self) {
        let pixels = self
            .red
            .iter_mut()
            .zip(self.green.iter_mut())
            .zip(self.blue.iter_mut());
        for ((r, g), b) in pixels {
            let out = color_preserve_pixel(
                Rgb {
                    r: *r,
                    g: *g,
                    b: *b,
                },
                self.black,
                &self.curve,
            );
            *r = out.r;
            *g = out.g;
            *b = out.b;
        }
    }
}

/// The black point every case runs after: the shapes put samples below it.
const BLACK: f32 = 0.02;

/// A GHS of every form `b` selects (the logarithmic limit, `b < 0`, the exponential limit and
/// `b > 0`), with the symmetry point and both protection points inside the shapes' range, so every
/// case meets the shadow tail, the mirrored base, the base and the highlight tail.
fn ghs_curves() -> impl Iterator<Item = GhsCurve> {
    [-3.0, -1.0, -0.5, 0.0, 0.5, 2.0]
        .map(|b| {
            GhsCurve::new(GhsShape {
                d: 5.0,
                b,
                sp: 0.1,
                lp: 0.02,
                hp: 0.9,
            })
            .expect("a GHS of strength 5")
        })
        .into_iter()
}

/// Every tier over three planes drawn from each shape: intensities below the black point (black on
/// both paths), inside the curve, and above the highlight cap.
fn color_preserve_matches_scalar<T: VectorTone + ToneCurve>(curve: T) {
    let black = BlackPoint::new(BLACK);
    assert_simd_matches_scalar(SWEEP_WIDTHS, |tier, shape, width| {
        let mut scalar = [
            shape.row(width, 0),
            shape.row(width, 1),
            shape.row(width, 2),
        ];
        let mut simd = scalar.clone();
        let [red, green, blue] = &mut scalar;
        ToneColorPreserve {
            red,
            green,
            blue,
            black,
            curve,
        }
        .run_scalar();
        let [red, green, blue] = &mut simd;
        tier.run(ToneColorPreserve {
            red,
            green,
            blue,
            black,
            curve,
        });
        ScalarSimd::new(scalar.concat(), simd.concat())
    });
}

fn plane_matches_scalar<T: VectorTone + ToneCurve>(curve: T) {
    let black = BlackPoint::new(BLACK);
    assert_simd_matches_scalar(SWEEP_WIDTHS, |tier, shape, width| {
        let mut scalar = shape.row(width, 0);
        let mut simd = scalar.clone();
        TonePlane {
            plane: &mut scalar,
            black,
            curve,
        }
        .run_scalar();
        tier.run(TonePlane {
            plane: &mut simd,
            black,
            curve,
        });
        ScalarSimd::new(scalar, simd)
    });
}

/// A NaN sample shows as black on every tier and on the scalar path: on the plane, and in any
/// channel of a color pixel, whose other channels go black with it as their intensity is NaN.
fn a_nan_sample_is_black<T: VectorTone + ToneCurve>(curve: T) {
    let black = BlackPoint::new(BLACK);
    let mut scalar = [f32::NAN, 0.5];
    TonePlane {
        plane: &mut scalar,
        black,
        curve,
    }
    .run_scalar();
    assert_eq!(scalar[0], 0.0);
    let mut red = [f32::NAN, 0.3];
    let mut green = [0.2, f32::NAN];
    let mut blue = [0.2, 0.2];
    ToneColorPreserve {
        red: &mut red,
        green: &mut green,
        blue: &mut blue,
        black,
        curve,
    }
    .run_scalar();
    assert_eq!([red, green, blue], [[0.0; 2]; 3]);
    for tier in IsaTier::supported() {
        let mut plane = [f32::NAN, 0.5];
        tier.run(TonePlane {
            plane: &mut plane,
            black,
            curve,
        });
        assert_eq!(plane[0], 0.0, "{tier}");
        let (mut red, mut green, mut blue) = ([f32::NAN, 0.3], [0.2, f32::NAN], [0.2, 0.2]);
        tier.run(ToneColorPreserve {
            red: &mut red,
            green: &mut green,
            blue: &mut blue,
            black,
            curve,
        });
        assert_eq!([red, green, blue], [[0.0; 2]; 3], "{tier}");
    }
}

/// A sample below black stays black under a softening as small as a sky of σ 1e-7 takes, where the
/// steps of `asinh` for a positive argument give −0.024 75 / 1e-9 a value above 0.
#[test]
fn a_sample_far_below_black_is_black_under_any_softening() {
    let curve = AsinhCurve::new(1e-9);
    assert_eq!(curve.eval(-0.024_75), 0.0);
    for tier in IsaTier::supported() {
        let mut plane = [-0.024_75; 9];
        tier.run(TonePlane {
            plane: &mut plane,
            black: BlackPoint::new(0.0),
            curve,
        });
        assert_eq!(plane, [0.0; 9], "{tier}");
    }
}

#[test]
fn asinh_and_identity_kernels_match_scalar() {
    for beta in [0.05, 1e-9] {
        let curve = AsinhCurve::new(beta);
        plane_matches_scalar(curve);
        color_preserve_matches_scalar(curve);
        a_nan_sample_is_black(curve);
    }
    plane_matches_scalar(IdentityCurve);
    color_preserve_matches_scalar(IdentityCurve);
    a_nan_sample_is_black(IdentityCurve);
}

/// Midtones that brighten, down to what a sky of σ 3e-9 takes, the identity, and ones that darken.
#[test]
fn mtf_kernels_match_scalar() {
    for midtones in [2.5e-8, 0.01, 0.3, 0.5, 0.9] {
        let curve = MtfCurve { midtones };
        plane_matches_scalar(curve);
        color_preserve_matches_scalar(curve);
        a_nan_sample_is_black(curve);
    }
}

#[test]
fn ghs_kernels_match_scalar() {
    for curve in ghs_curves() {
        plane_matches_scalar(curve);
        color_preserve_matches_scalar(curve);
        a_nan_sample_is_black(curve);
    }
}
