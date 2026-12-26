#[cfg(feature = "real-data")]
mod real_data;

use crate::image::flags::quality_flags::QualityFlags;
use crate::image_ops::stretch::test_internals::ToneCurve;
use crate::image_ops::stretch::*;
use crate::internals::assertions::assert_close;
use crate::internals::images::{mono_image, rgb_image};
use crate::math::statistics;
use crate::math::statistics::subsample::{MAX_STATISTIC_SAMPLES, Subsample};
use common::Rng;
use common::USize2;
use std::array;
use std::f32::consts::LN_10;
use std::iter;

impl Curve {
    fn eval(&self, x: f32) -> f32 {
        let x = self.black.rescale(x);
        match self.tone {
            Tone::Identity => IdentityCurve.eval(x),
            Tone::Mtf(c) => c.eval(x),
            Tone::Asinh(c) => c.eval(x),
            Tone::Ghs(c) => c.eval(x),
        }
    }
}

fn median_of(v: &[f32]) -> f32 {
    let mut c = v.to_vec();
    statistics::median_mut(&mut c)
}

/// How far f32 `MTF(m, x) = (m − 1)x / ((2m − 1)x − m)` can sit from its exact value `v`: two
/// roundings above the line, three in the denominator (which cancels by
/// `κ = (|2m − 1|·x + m) / |(2m − 1)x − m|`) and the division, half an ulp each: `(3κ + 3)·ε/2`.
fn mtf_bound(m: f32, x: f32, v: f32) -> f32 {
    let kappa = ((2.0 * m - 1.0).abs() * x + m) / ((2.0 * m - 1.0) * x - m).abs();
    (3.0 * kappa + 3.0) * f32::EPSILON / 2.0 * v
}

/// The fixed points, the identity and the direction: `MTF(m, 0) = 0` and `MTF(m, 1) = 1` take
/// their own branches; `MTF(m, m) = (m − 1)m / (2m(m − 1)) = ½`; at `m = ½` the denominator is
/// `−½` and `MTF = x` exactly; and at x = ¼, `m = ¾` darkens to `−1/16 / −5/8 = 0.1`, every operand
/// exact and the quotient rounded once.
#[test]
fn mtf_fixed_points_identity_and_direction() {
    for &m in &[0.1f32, 0.25, 0.5, 0.75, 0.9] {
        assert_eq!(mtf(m, 0.0), 0.0, "MTF(m,0) = 0");
        assert_eq!(mtf(m, 1.0), 1.0, "MTF(m,1) = 1");
        assert_close!(
            mtf(m, m),
            0.5,
            mtf_bound(m, m, 0.5),
            "MTF(m,m) = 0.5 for m={m}"
        );
    }
    for &x in &[0.1f32, 0.3, 0.7, 0.9] {
        assert_eq!(mtf(0.5, x), x, "MTF(0.5,·) is the identity");
    }
    assert_eq!(mtf(0.75, 0.25), 0.1, "m > 0.5 darkens");
}

#[test]
fn mtf_monotonic_increasing() {
    for &m in &[0.1f32, 0.3, 0.5, 0.7, 0.9] {
        let mut prev = f32::NEG_INFINITY;
        for i in 0..=100 {
            let y = mtf(m, i as f32 / 100.0);
            assert!(y >= prev - 1e-7, "MTF must be monotonic (m={m})");
            prev = y;
        }
    }
}

/// The midtones balance that maps `x0` onto `t` is `MTF(t, x0)`: `MTF(MTF(t, x0), x0) = t`. The
/// f32 composition is the f64 one at the f32 `m` to [`mtf_bound`].
#[test]
fn mtf_self_inverse_identity() {
    let mtf64 = |m: f64, x: f64| ((m - 1.0) * x) / ((2.0 * m - 1.0) * x - m);
    for &x0 in &[0.02f32, 0.05, 0.1, 0.3] {
        for &t in &[0.1f32, 0.25, 0.4] {
            let (x, target) = (f64::from(x0), f64::from(t));
            assert_close!(
                mtf64(mtf64(target, x), x),
                target,
                1e-14,
                "f64, x0={x0}, t={t}"
            );
            let m = mtf(t, x0);
            let exact = mtf64(f64::from(m), x);
            let got = mtf(m, x0);
            assert_close!(got, exact, mtf_bound(m, x0, got), "x0={x0}, t={t}");
        }
    }
}

#[test]
fn asinh_endpoints_and_monotonic() {
    for &beta in &[0.01f32, 0.1, 1.0, 10.0] {
        let c = AsinhCurve::new(beta);
        // asinh(0) = 0 exactly; asinh(1/β) times its own reciprocal rounds twice.
        assert_eq!(c.eval(0.0), 0.0, "f(0) = 0 (beta={beta})");
        assert_close!(c.eval(1.0), 1.0, f32::EPSILON, "f(1) = 1 (beta={beta})");
        let mut prev = f32::NEG_INFINITY;
        for i in 0..=100 {
            let y = c.eval(i as f32 / 100.0);
            // x/β, asinhf, the scale and the clamp are each monotone, rounding included.
            assert!(y >= prev, "asinh stretch must be monotonic (beta={beta})");
            prev = y;
        }
    }
}

fn asinh_reference(beta: f32, x: f32) -> f64 {
    let beta = f64::from(beta);
    (f64::from(x) / beta).libm_asinh() / (1.0 / beta).libm_asinh()
}

/// The f32 curve rounds `1/β` and `x · (1/β)` (2ε on the numerator's argument, ε on the norm's),
/// takes the kernels' `asinh` twice (2ε each), the reciprocal of the norm and the product (ε
/// each): 9ε.
const ASINH_EVAL_BOUND: f32 = 9.0 * f32::EPSILON;

/// A smaller `β` lifts a faint value higher, and a large one nears the identity: at β = 1000,
/// `x(1 + (1 − x²)/(6β²))` is 0.5 + 6e-8 at 0.5, inside one ulp. Hand-computed at β = 0.01:
/// `f(0.1) = asinh(10)/asinh(100) = 2.998223/5.298342 = 0.565879`.
#[test]
fn asinh_beta_controls_strength() {
    let aggressive = AsinhCurve::new(0.01).eval(0.05);
    let gentle = AsinhCurve::new(1.0).eval(0.05);
    assert!(
        aggressive > gentle,
        "smaller beta lifts faint signal more ({aggressive} vs {gentle})"
    );
    for (beta, x) in [(0.01f32, 0.05f32), (1.0, 0.05), (1000.0, 0.5), (0.01, 0.1)] {
        let expected = asinh_reference(beta, x);
        let got = AsinhCurve::new(beta).eval(x);
        assert!(
            (f64::from(got) - expected).abs() <= f64::from(ASINH_EVAL_BOUND) * expected,
            "beta {beta}, x {x}: {got} vs {expected}"
        );
    }
    assert!((asinh_reference(1000.0, 0.5) - 0.5).abs() < 1e-7);
    assert!((asinh_reference(0.01, 0.1) - 0.565_879).abs() < 1e-6);
}

/// Every reachable median lands on its target, down to the near-zero sky a background subtraction
/// leaves. The solver bisects on the curve itself and ends on adjacent f32 exponents `m = log₁₀ β`
/// whose curves bracket the target. `|d ln g / d ln β| ≤ 1`, so one ulp of `m` moves the exact
/// curve by at most `ln 10 · ulp(m)` relative, and `10^m` rounds on each side (2ε); each f32 curve
/// is within [`ASINH_EVAL_BOUND`] of its exact one: together `ln 10 · ulp(m) + 20ε` relative.
#[test]
fn solve_beta_hits_target_background() {
    for &(median, target) in &[
        (0.05f32, 0.2f32),
        (0.1, 0.25),
        (0.02, 0.15),
        (1e-5, 0.2),
        (1e-3, 0.2),
    ] {
        let beta = solve_asinh_beta(median, target).unwrap();
        let got = AsinhCurve::new(beta).eval(median);
        let exponent = beta.libm_log10().abs();
        let ulp = exponent.next_up() - exponent;
        let bound = (LN_10 * ulp + 20.0 * f32::EPSILON) * target;
        assert!(
            (got - target).abs() <= bound,
            "median {median} -> {got}, want {target} within {bound:e}"
        );
    }
}

/// A background at or below zero gives a brightening curve nothing to lift, and a median at or
/// above the target cannot be brought down by one: both auto stretches report it.
#[test]
fn auto_stretches_report_an_unreachable_background() {
    for median in [0.0f32, -0.001, 0.25, 0.9] {
        assert!(
            solve_asinh_beta(median, 0.2).is_none(),
            "asinh: median {median}"
        );
    }
    // Both curves fail at each check of their black point: at white (1.5 − 1.5σ is past 1), and the
    // median at or below it, or at white. Past those the STF reaches every median, and auto asinh,
    // which only brightens, those below its target.
    let both: &[AutoStretch] = &[AutoStretch::Stf, AutoStretch::Asinh];
    for (median, sigma, failing) in [
        (1.5f32, 0.001f32, both),
        (0.0, 0.001, both),
        (-0.001, 0.001, both),
        (1.0, 0.001, both),
        (1e-5, 1.0, &[]),
        (0.999_99, 1.0, &[AutoStretch::Asinh]),
    ] {
        for &method in both {
            let ctx = format!("{method}: median {median}, sigma {sigma}");
            match (Bg { median, sigma }).auto_curve(method, 1.5, 0.2) {
                // A median 1e-5 from white leaves the MTF's denominator 1.25e-5, and each of the
                // four roundings beside 1, 6e-8, is 0.5 % of it.
                Ok(curve) => {
                    assert!(!failing.contains(&method), "{ctx}");
                    assert_close!(curve.eval(median), 0.2, 0.02 * 0.2, "{ctx}");
                }
                Err(error) => {
                    assert!(failing.contains(&method), "{ctx}");
                    assert!(
                        matches!(
                            error,
                            OpError::UnreachableBg { method: named, median: reported, .. }
                                if reported == median && named == method
                        ),
                        "{ctx}"
                    );
                }
            }
        }
    }

    let original = vec![-0.001f32, 0.0, 0.001, -0.002];
    let mut image = mono_image(USize2::new(2, 2), original.clone());
    assert!(matches!(
        Stretch::auto_asinh().apply(&mut image),
        Err(OpError::UnreachableBg { .. })
    ));
    assert_eq!(image.channel(0).pixels(), original.as_slice());
}

#[test]
fn stf_params_hand_computed() {
    // median=0.1, sigma=0.02, shadow_sigmas=1.0, target=0.25:
    //   black = 0.1 - 0.02 = 0.08
    //   rescaled median = (0.1-0.08)/(1-0.08) = 0.0217391
    //   midtones = MTF(0.25, 0.0217391) = 0.0625
    //   eval(0.1) = MTF(0.0625, 0.0217391) = 0.25   (self-inverse: median maps to target)
    // A few f32 roundings along the way; 16ε holds them.
    let c = Bg {
        median: 0.1,
        sigma: 0.02,
    }
    .auto_curve(AutoStretch::Stf, 1.0, 0.25)
    .unwrap();
    let near = |got: f32, expected: f32| (got - expected).abs() <= 16.0 * f32::EPSILON * expected;
    assert_eq!(c.black.black, 0.1 - 0.02, "black");
    assert_eq!(c.black.inv_range, 1.0 / (1.0 - c.black.black), "inv_range");
    let Tone::Mtf(tone) = c.tone else {
        panic!("an STF curve is an MTF");
    };
    assert!(near(tone.midtones, 0.0625), "midtones = {}", tone.midtones);
    assert!(
        near(c.eval(0.1), 0.25),
        "the median maps to the target: {}",
        c.eval(0.1)
    );
}

/// A sky as deep as a long stack's lands on its target: a median of 0.01 and a σ of 3e-6 put the
/// black point 8.4e-6 below it, 8.485e-6 of the range left, and the midtones balance at
/// `MTF(0.25, 8.485e-6) = 0.75 · 8.485e-6 / 0.25 = 2.5e-5`.
#[test]
fn a_deep_sky_lands_on_its_target() {
    for sigma in [1e-5f32, 3e-6, 1e-7] {
        let bg = Bg {
            median: 0.01,
            sigma,
        };
        for curve in [AutoStretch::Stf, AutoStretch::Asinh] {
            let fitted = bg.auto_curve(curve, 2.8, 0.25).unwrap();
            assert_close!(fitted.eval(0.01), 0.25, 1e-5, "{curve}, σ {sigma}");
        }
    }
}

/// The automatic presets are PixInsight AutoSTF's: the black point 2.8 normalized MADs below the
/// median, and the median on 0.25. A median of 0.1 and a σ of 0.02 put it at 0.1 − 0.056 = 0.044.
/// More shadow sigmas lower the black point, the same way for both auto methods.
#[test]
fn the_auto_black_point_is_autostfs() {
    assert_eq!(StretchMethod::AUTO_SHADOW_SIGMAS, 2.8);
    assert_eq!(StretchMethod::AUTO_TARGET_BG, 0.25);
    let bg = Bg {
        median: 0.1,
        sigma: 0.02,
    };
    let preset = |curve: AutoStretch, shadow_sigmas: f32| {
        bg.auto_curve(curve, shadow_sigmas, StretchMethod::AUTO_TARGET_BG)
            .unwrap()
            .black
            .black
    };
    for curve in [AutoStretch::Stf, AutoStretch::Asinh] {
        assert_eq!(
            preset(curve, StretchMethod::AUTO_SHADOW_SIGMAS),
            0.1 - 2.8 * 0.02
        );
        assert_eq!(preset(curve, 1.0), 0.1 - 0.02);
        assert_eq!(preset(curve, 3.0), 0.1 - 3.0 * 0.02);
    }
}

#[test]
fn ghs_endpoints_and_monotonic_across_b_family() {
    for &b in &[-2.0f32, -1.4, -1.0, -0.3, 0.0, 0.5, 1.0, 3.0] {
        for &d in &[0.5f32, 2.0, 6.0] {
            let c = GhsCurve::new(GhsShape {
                d,
                b,
                sp: 0.3,
                lp: 0.0,
                hp: 1.0,
            })
            .unwrap();
            assert_eq!(c.eval(0.0), 0.0, "f(0)=0 (b={b}, d={d})");
            assert!(
                (c.eval(1.0) - 1.0).abs() <= GHS_EVAL_BOUND,
                "f(1)=1 (b={b}, d={d})"
            );
            let mut prev = f32::NEG_INFINITY;
            for i in 0..=200 {
                let y = c.eval(i as f32 / 200.0);
                assert!(y >= prev, "monotonic (b={b}, d={d})");
                prev = y;
            }
        }
    }
}

fn ghs_reference_t(d: f64, b: f64, u: f64) -> f64 {
    if b == 0.0 {
        1.0 - (-d * u).libm_exp()
    } else if b == -1.0 {
        (d * u).libm_ln_1p()
    } else if b < 0.0 {
        (1.0 - (1.0 - b * d * u).libm_powf((b + 1.0) / b)) / (d * (b + 1.0))
    } else {
        1.0 - (1.0 + b * d * u).libm_powf(-1.0 / b)
    }
}

fn ghs_reference_tp(d: f64, b: f64, u: f64) -> f64 {
    if b == 0.0 {
        d * (-d * u).libm_exp()
    } else if b == -1.0 {
        d / (1.0 + d * u)
    } else if b < 0.0 {
        (1.0 - b * d * u).libm_powf(1.0 / b)
    } else {
        d * (1.0 + b * d * u).libm_powf(-(1.0 + b) / b)
    }
}

/// The textbook GHS of `shape` in f64: the base `T` and slope per `b` branch, the mirror about
/// `sp`, the linear tails past `lp` and `hp`, normalized to [0, 1].
fn ghs_reference(shape: GhsShape, x: f64) -> f64 {
    let [d, b, sp, lp, hp] = [shape.d, shape.b, shape.sp, shape.lp, shape.hp].map(f64::from);
    let t = |u: f64| ghs_reference_t(d, b, u);
    let tp = |u: f64| ghs_reference_tp(d, b, u);
    let raw = |x: f64| {
        if x < lp {
            tp(sp - lp) * (x - lp) - t(sp - lp)
        } else if x < sp {
            -t(sp - x)
        } else if x < hp {
            t(x - sp)
        } else {
            tp(hp - sp) * (x - hp) + t(hp - sp)
        }
    };
    ((raw(x) - raw(0.0)) / (raw(1.0) - raw(0.0))).clamp(0.0, 1.0)
}

/// The f32 curve against the f64 textbook one at every 1/400 of [0, 1], through both limits of `b`
/// (at them, and 2e-6 and 1e-5 off them, where the textbook forms cancel in f32 by up to 21%) and
/// across `d` and the protection points. The f64 forms are accurate to ~1e-10 there; the f32 curve
/// rounds each base value to a few ε and divides by a range of order one, held to 64ε.
#[test]
fn ghs_matches_an_f64_reference_through_both_limits() {
    let bound = 64.0 * f64::from(f32::EPSILON);
    for b in [
        -3.0f32,
        -1.0 - 1e-5,
        -1.0 - 2e-6,
        -1.0,
        -1.0 + 2e-6,
        -1.0 + 1e-5,
        -0.5,
        -1e-5,
        -2e-6,
        0.0,
        2e-6,
        1e-5,
        0.5,
        2.0,
    ] {
        // The last two are strengths of 5 and 10, the widest offered.
        for d in [0.5f32, 5.0, 12.0, 147.413_16, 22_025.465] {
            for (sp, lp, hp) in [(0.3f32, 0.0f32, 1.0f32), (0.4, 0.15, 0.85)] {
                let shape = GhsShape { d, b, sp, lp, hp };
                let curve = GhsCurve::new(shape).unwrap();
                for i in 0..=400 {
                    let x = i as f32 / 400.0;
                    let expected = ghs_reference(shape, f64::from(x));
                    let got = f64::from(curve.eval(x));
                    assert!(
                        (got - expected).abs() <= bound,
                        "b {b}, d {d}, sp {sp}: at {x} {got} vs {expected}"
                    );
                }
            }
        }
    }
}

/// The slope the linear tails take is the base's derivative. Away from the limits of `b`, the
/// textbook slope is the central difference of the textbook base in f64 (step 1e-5: truncation
/// `h²·T‴/6` under 1e-8 of it for these `d`, rounding `ε·T/h` under 1e-10); near them the textbook
/// forms cancel by `1/|b + 1|`, too much for a difference. At every `b` the f32 base and slope are
/// the textbook ones, each at the scale its branch fixes (`1/d` at `b = −1`, 1 elsewhere), to 16ε
/// relative.
#[test]
fn ghs_slope_is_the_derivative_of_the_base() {
    let h = 1e-5;
    for b in [-3.0f32, -1.0 - 1e-5, -1.0, -0.5, -2e-6, 0.0, 2e-6, 0.5, 2.0] {
        for d in [0.5f32, 5.0] {
            let (b64, d64) = (f64::from(b), f64::from(d));
            let scale = if b == -1.0 { 1.0 / d64 } else { 1.0 };
            for i in 1..20 {
                let u = f64::from(i) / 20.0;
                let far_from_the_limits = [-3.0, -1.0, -0.5, 0.0, 0.5, 2.0].contains(&b);
                if far_from_the_limits {
                    let difference = (ghs_reference_t(d64, b64, u + h)
                        - ghs_reference_t(d64, b64, u - h))
                        / (2.0 * h);
                    let slope = ghs_reference_tp(d64, b64, u);
                    assert!(
                        (difference - slope).abs() <= 1e-7 * slope,
                        "b {b}, d {d}, u {u}: {difference} vs {slope}"
                    );
                }
                let near = |got: f32, expected: f64| {
                    (f64::from(got) - expected).abs()
                        <= 16.0 * f64::from(f32::EPSILON) * expected.abs()
                };
                let u32 = u as f32;
                let t = ghs_reference_t(d64, b64, f64::from(u32)) * scale;
                let tp = ghs_reference_tp(d64, b64, f64::from(u32)) * scale;
                let shape = GhsShape {
                    d,
                    b,
                    sp: 0.0,
                    lp: 0.0,
                    hp: 1.0,
                };
                assert!(near(shape.base(u32), t), "b {b}, d {d}, u {u}: T");
                assert!(near(shape.base_slope(u32), tp), "b {b}, d {d}, u {u}: T′");
            }
        }
    }
}

/// `d = 0` is no curve at all: the stretch takes the identity tone.
#[test]
fn ghs_identity_when_d_zero() {
    let shape = GhsShape {
        d: 0.0,
        b: 1.0,
        sp: 0.3,
        lp: 0.1,
        hp: 0.9,
    };
    assert!(GhsCurve::new(shape).is_none());
    let method = StretchMethod::Ghs {
        black_point: 0.0,
        strength: 0.0,
        local_intensity: 1.0,
        symmetry_point: 0.3,
        shadow_protection: 0.1,
        highlight_protection: 0.9,
    };
    let curve = Curve::of(method, || {
        unreachable!("an explicit curve measures nothing")
    })
    .unwrap();
    assert!(matches!(curve.tone, Tone::Identity));
    for (x, expected) in [
        (-0.5f32, 0.0),
        (0.0, 0.0),
        (0.05, 0.05),
        (0.3, 0.3),
        (1.0, 1.0),
        (1.5, 1.0),
    ] {
        assert_eq!(curve.eval(x), expected, "d=0 is the identity at {x}");
    }
}

/// Every intermediate of `eval` lies in `[t0, T4(1)]`, the span the normalization maps to [0, 1],
/// so each of its four roundings and the base's few costs at most ε of the output: 8ε absolute.
const GHS_EVAL_BOUND: f32 = 8.0 * f32::EPSILON;

/// `b = 0`, `sp = lp = 0`, `hp = 1`, `d = 2` reduces to `f(x) = (1 − e^(−2x)) / (1 − e^(−2))`:
/// `f(0.5) = 0.632121/0.864665 = 0.731059`, `f(0.25) = 0.393469/0.864665 = 0.455054`, the f64
/// reference, met to [`GHS_EVAL_BOUND`].
#[test]
fn ghs_exponential_b0_hand_computed() {
    let shape = GhsShape {
        d: 2.0,
        b: 0.0,
        sp: 0.0,
        lp: 0.0,
        hp: 1.0,
    };
    let c = GhsCurve::new(shape).unwrap();
    for (x, hand) in [(0.5f32, 0.731_059), (0.25, 0.455_054)] {
        let closed = (1.0 - (-2.0 * f64::from(x)).libm_exp()) / (1.0 - (-2.0f64).libm_exp());
        assert!((closed - hand).abs() < 1e-6, "{closed} vs {hand}");
        let reference = ghs_reference(shape, f64::from(x));
        assert!(
            (reference - closed).abs() < 1e-15,
            "{reference} vs {closed}"
        );
        assert!(
            (f64::from(c.eval(x)) - closed).abs() <= f64::from(GHS_EVAL_BOUND),
            "f({x}) = {}",
            c.eval(x)
        );
    }
}

/// The tails are straight: `f(0) = 0`, so `f(lp/2) = f(lp)/2`, and `f(1) = 1`, so
/// `f(0.9) = (f(0.8) + 1)/2`, to two evaluations' [`GHS_EVAL_BOUND`].
#[test]
fn ghs_protection_tails_are_linear() {
    let c = GhsCurve::new(GhsShape {
        d: 3.0,
        b: 1.0,
        sp: 0.5,
        lp: 0.2,
        hp: 0.8,
    })
    .unwrap();
    assert_eq!(c.eval(0.0), 0.0);
    assert_eq!(c.eval(1.0), 1.0);
    assert!(
        (c.eval(0.1) - 0.5 * c.eval(0.2)).abs() <= 2.0 * GHS_EVAL_BOUND,
        "shadow tail linear from the origin"
    );
    assert!(
        (c.eval(0.9) - f32::midpoint(c.eval(0.8), 1.0)).abs() <= 2.0 * GHS_EVAL_BOUND,
        "highlight tail linear to white"
    );
}

/// No jump at `lp`, `sp` or `hp` (`b = −1.4` runs the general `b < 0` form): across one ulp of a
/// breakpoint the curve moves by its slope there times that ulp, plus each side's
/// [`GHS_EVAL_BOUND`]. The tails are tangent to the base, which
/// [`ghs_slope_is_the_derivative_of_the_base`] holds, so the curve is C¹ there too.
#[test]
fn ghs_continuous_at_breakpoints() {
    let (d, b, sp, lp, hp) = (2.5, -1.4, 0.4, 0.15, 0.85);
    let c = GhsCurve::new(GhsShape { d, b, sp, lp, hp }).unwrap();
    for bp in [lp, sp, hp] {
        let below = bp.next_down();
        let slope = c.shape.base_slope((bp - sp).abs()) * c.inv_range;
        let bound = slope * (bp - below) + 2.0 * GHS_EVAL_BOUND;
        let jump = (c.eval(bp) - c.eval(below)).abs();
        assert!(jump <= bound, "at {bp}: {jump:e} > {bound:e}");
    }
}

#[test]
fn ghs_clamps_out_of_range_input() {
    let c = GhsCurve::new(GhsShape {
        d: 2.0,
        b: 1.0,
        sp: 0.3,
        lp: 0.0,
        hp: 0.9,
    })
    .unwrap();
    assert_eq!(
        c.eval(5.0),
        1.0,
        "above-1 input (a bright star) clamps to white"
    );
    assert_eq!(c.eval(-2.0), 0.0, "negative input clamps to black");
}

/// The strength is `ln(D + 1)`: `ln 3` is a D of 2, whose curve at `b = 0`, `sp = lp = 0`, `hp = 1`
/// takes 0.5 to `0.632121/0.864665 = 0.731059`.
#[test]
fn ghs_strength_is_the_log_of_the_stretch_factor() {
    let method = StretchMethod::Ghs {
        black_point: 0.0,
        strength: 3.0f32.libm_ln(),
        local_intensity: 0.0,
        symmetry_point: 0.0,
        shadow_protection: 0.0,
        highlight_protection: 1.0,
    };
    let curve = Curve::of(method, || {
        unreachable!("an explicit curve measures nothing")
    })
    .unwrap();
    assert_close!(curve.eval(0.5), 0.731_059, 16.0 * f32::EPSILON);
}

#[test]
fn ghs_end_to_end_lifts_the_background() {
    let mut px: Vec<f32> = (0..90).map(|i| 0.04 + (i % 3) as f32 * 0.01).collect();
    px.extend(iter::repeat_n(0.8f32, 10));
    let mut img = mono_image(USize2::new(10, 10), px.clone());
    Stretch {
        method: StretchMethod::Ghs {
            black_point: 0.0,
            strength: 1.791_759,
            local_intensity: 0.0,
            symmetry_point: 0.1,
            shadow_protection: 0.0,
            highlight_protection: 1.0,
        },
        color: ColorMode::ColorPreserving,
    }
    .apply(&mut img)
    .unwrap();
    let out = img.channel(0).to_vec();
    assert!(median_of(&out) > median_of(&px), "background lifted");
    assert!(out[95] > out[0], "stars stay brighter than the background");
}

#[test]
fn color_preserving_keeps_channel_ratio_and_caps_highlights() {
    // Two pixels with a 2:1:1 R:G:B ratio; pixel 1 is bright enough to trip the highlight guard.
    let mut img = rgb_image(
        USize2::new(2, 1),
        [vec![0.3, 0.9], vec![0.15, 0.45], vec![0.15, 0.45]],
    );
    let cfg = Stretch {
        method: StretchMethod::Ghs {
            black_point: 0.0,
            strength: 3.044_522,
            local_intensity: -1.0,
            symmetry_point: 0.0,
            shadow_protection: 0.0,
            highlight_protection: 1.0,
        },
        color: ColorMode::ColorPreserving,
    };
    cfg.apply(&mut img).unwrap();
    let r = img.channel(0).to_vec();
    let g = img.channel(1).to_vec();
    let b = img.channel(2).to_vec();
    // 0.3/0.15 is 2 exactly in f32; the one gain rounds each channel once (2ε on the ratio), the
    // highlight cap once more (4ε), and leaves the brightest channel at 1 to its two roundings.
    let ratio = |px: usize| r[px] / g[px];
    assert!((ratio(0) - 2.0).abs() <= 4.0 * f32::EPSILON, "{}", ratio(0));
    assert_eq!(g[0], b[0]);
    assert!(r[0] < 1.0, "pixel 0 stays below white");
    assert!((ratio(1) - 2.0).abs() <= 8.0 * f32::EPSILON, "{}", ratio(1));
    assert!((r[1] - 1.0).abs() <= 2.0 * f32::EPSILON, "{}", r[1]);
}

#[test]
fn per_channel_neutralizes_color_preserving_keeps_it() {
    // Background redder (R≈0.20) than green/blue (≈0.05), plus one white star.
    let r = vec![0.20, 0.21, 0.19, 0.20, 0.50];
    let g = vec![0.05, 0.06, 0.04, 0.05, 0.50];
    let b = vec![0.05, 0.06, 0.04, 0.05, 0.50];
    let mut linked = rgb_image(USize2::new(5, 1), [r.clone(), g.clone(), b.clone()]);
    let mut unlinked = rgb_image(USize2::new(5, 1), [r, g, b]);

    Stretch::auto_stf().apply(&mut linked).unwrap();
    Stretch {
        method: StretchMethod::Auto {
            curve: AutoStretch::Stf,
            shadow_sigmas: 1.0,
            target_bg: 0.25,
        },
        color: ColorMode::PerChannel,
    }
    .apply(&mut unlinked)
    .unwrap();

    let lr = linked.channel(0).to_vec();
    let lg = linked.channel(1).to_vec();
    let ur = unlinked.channel(0).to_vec();
    let ug = unlinked.channel(1).to_vec();
    // Color-preserving keeps the red bias in the background.
    assert!(
        lr[0] > lg[0] + 0.1,
        "color-preserving keeps red > green ({}, {})",
        lr[0],
        lg[0]
    );
    // Per-channel maps each channel's own median — pixel 0 in both — onto the target: a
    // neutral, to a few f32 roundings (16ε).
    for (channel, value) in [("red", ur[0]), ("green", ug[0])] {
        assert!(
            (value - 0.25).abs() <= 16.0 * f32::EPSILON * 0.25,
            "{channel} background {value}"
        );
    }
}

#[test]
fn end_to_end_mono_auto_stf_brightens_background_to_target() {
    // Background ~0.05 with spread (MAD > 0) plus bright stars.
    let mut px = Vec::new();
    for i in 0..90 {
        px.push(0.04 + (i % 3) as f32 * 0.01); // {0.04, 0.05, 0.06} -> median 0.05, MAD 0.01
    }
    px.extend(iter::repeat_n(0.6f32, 10));
    let input_median = median_of(&px);

    let mut img = mono_image(USize2::new(10, 10), px);
    let target_bg = StretchMethod::AUTO_TARGET_BG;
    Stretch::auto_stf().apply(&mut img).unwrap();
    let out = img.channel(0).to_vec();

    // The curve is built to map the median onto the target, to a few f32 roundings (16ε).
    let out_median = median_of(&out);
    assert!(out_median > input_median, "{out_median} > {input_median}");
    assert!(
        (out_median - target_bg).abs() <= 16.0 * f32::EPSILON * target_bg,
        "the background lands on {target_bg}: {out_median}"
    );
    // Monotonic mapping: a star pixel (input 0.6) stays brighter than the background.
    assert!(out[95] > out[0], "stars stay brighter than the background");
}

/// Past [`MAX_STATISTIC_SAMPLES`] pixels the auto stretches sample with a stride: 1001 × 1000 takes
/// every second pixel. A pixel holding a fill is left out and the stride runs over the others: of
/// a 2 000 001-pixel image with its first pixel flagged `NO_DATA`, the 2 000 000 others are sampled
/// every second one, from pixel 1.
#[test]
fn subsampled_intensity_is_the_intensity_plane_subsampled() {
    let size = USize2::new(1001, 1000);
    let plane = |seed: u32| -> Vec<f32> {
        (0..size.pixel_count() as u32)
            .map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(seed) >> 8) as f32 / 16_777_216.0)
            .collect()
    };
    let image = rgb_image(size, [plane(1), plane(2), plane(3)]);
    let sample = Subsample::new(size.pixel_count(), MAX_STATISTIC_SAMPLES);
    assert_eq!(sample.count(), 500_500);
    let expected: Vec<f32> = sample.of(image.intensity_plane().pixels()).collect();
    assert_eq!(image.intensity().statistic_values(), expected);

    let size = USize2::new(2_000_001, 1);
    let mut image = mono_image(size, (0..size.pixel_count()).map(|i| i as f32).collect());
    image.set_flags(PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &[0]));
    let values = image.intensity().statistic_values();
    assert_eq!(values.len(), 1_000_000);
    assert_eq!(values[..3], [1.0, 3.0, 5.0]);
}

/// An image of fills alone has nothing for an auto stretch to measure.
#[test]
fn an_auto_stretch_of_no_data_is_refused() {
    let size = USize2::new(2, 1);
    let mut image = mono_image(size, vec![0.0; 2]);
    image.set_flags(PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &[0, 1]));
    assert!(matches!(
        Stretch::default().apply(&mut image),
        Err(OpError::NoData)
    ));
}

#[test]
fn default_config_is_color_preserving_auto_asinh() {
    let cfg = Stretch::default();
    assert_eq!(cfg.color, ColorMode::ColorPreserving);
    assert_eq!(cfg.method, StretchMethod::auto(AutoStretch::Asinh));
}

/// Faint Hα, (0.055, 0.05, 0.05) on a sky of 0.05, keeps its hue: the ratio is formed after the
/// black point, so with the black point on the sky what is left is pure red, and green and blue
/// come out 0 exactly. Formed with the sky in it, the same pixel comes out at 0.055 : 0.05, near
/// a neutral.
#[test]
fn faint_h_alpha_keeps_its_hue() {
    let stretch = |black_point: f32| {
        let mut image = rgb_image(USize2::new(1, 1), [vec![0.055], vec![0.05], vec![0.05]]);
        Stretch {
            method: StretchMethod::Ghs {
                black_point,
                strength: 4.615_121,
                local_intensity: -1.0,
                symmetry_point: 0.0,
                shadow_protection: 0.0,
                highlight_protection: 1.0,
            },
            color: ColorMode::ColorPreserving,
        }
        .apply(&mut image)
        .unwrap();
        [0, 1, 2].map(|channel| image.channel(channel).pixels()[0])
    };
    let [r, g, b] = stretch(0.05);
    assert!(r > 0.0, "{r}");
    assert_eq!([g, b], [0.0, 0.0]);
    let [r, g, _] = stretch(0.0);
    assert!((r / g - 1.1).abs() < 1e-5, "the control: {}", r / g);
}

/// The automatic black point sits below the sky, so a faint red pixel keeps its excess over it:
/// the output channels stand as `c − black`. The sky runs 0.049, 0.05, 0.051 under a pixel of
/// (0.055, 0.05, 0.05), giving each channel a median of 0.05 and a MAD of 0.001; the black point is
/// their mean median less 2.8 of their mean normalized MADs, and the output ratio meets `(0.055 − black) / (0.05 − black)` to the roundings of the rescale (2ε per channel) and
/// the one gain (ε each): 6ε.
#[test]
fn the_auto_black_point_keeps_a_faint_color() {
    let size = USize2::new(16, 16);
    let sky: Vec<f32> = (0..size.pixel_count())
        .map(|idx| [0.049, 0.05, 0.051][idx % 3])
        .collect();
    let (mut r, g, b) = (sky.clone(), sky.clone(), sky);
    r[1] = 0.055;
    let (g0, b0) = (g[1], b[1]);
    let mut image = rgb_image(size, [r, g, b]);
    let bg = Bg::of_image(&image).unwrap();
    assert_close!(bg.median, 0.05, f32::EPSILON * 0.05);
    assert_close!(bg.sigma, statistics::sigma_of_mad(0.001, 256), 1e-8);
    let black = bg.median - StretchMethod::AUTO_SHADOW_SIGMAS * bg.sigma;
    Stretch::auto_asinh().apply(&mut image).unwrap();
    let (out_r, out_g, out_b) = (
        image.channel(0).pixels()[1],
        image.channel(1).pixels()[1],
        image.channel(2).pixels()[1],
    );
    assert_eq!(g0, b0);
    assert_eq!(out_g, out_b);
    let expected = (0.055 - black) / (g0 - black);
    assert!(
        (out_r / out_g - expected).abs() <= 6.0 * f32::EPSILON * expected,
        "{} vs {expected}",
        out_r / out_g
    );
    assert!(expected > 1.5, "the excess is a real color: {expected}");
}

/// A color sky of independent noise a channel keeps it: the black point sits 2.8 of a channel's own
/// σ below its median, so a channel shows black at `Φ(−2.8) = 0.256 %` of the pixels, 671 ± 26 of
/// them. Placed by the σ of the combined intensity, √3 less, it would at `Φ(−1.617) = 5.3 %`.
#[test]
fn an_auto_stretch_keeps_a_color_skys_noise() {
    let size = USize2::new(512, 512);
    let mut rng = Rng::seeded(1);
    for stretch in [Stretch::auto_asinh(), Stretch::auto_stf()] {
        let sky = array::from_fn(|_| {
            (0..size.pixel_count())
                .map(|_| 0.05 + 0.001 * rng.standard_normal() as f32)
                .collect::<Vec<f32>>()
        });
        let mut image = rgb_image(size, sky);
        stretch.apply(&mut image).unwrap();
        for channel in 0..3 {
            let black = image
                .channel(channel)
                .pixels()
                .iter()
                .filter(|&&value| value == 0.0)
                .count();
            assert!(
                black.abs_diff(671) <= 130,
                "{:?}, channel {channel}: {black}",
                stretch.method
            );
        }
    }
}

#[test]
fn a_nan_sample_is_black_on_every_curve() {
    assert_eq!(MtfCurve { midtones: 0.2 }.eval(f32::NAN), 0.0);
    assert_eq!(AsinhCurve::new(0.05).eval(f32::NAN), 0.0);
    assert_eq!(
        GhsCurve::new(GhsShape {
            d: 3.0,
            b: 1.0,
            sp: 0.5,
            lp: 0.2,
            hp: 0.8
        })
        .unwrap()
        .eval(f32::NAN),
        0.0
    );
    assert_eq!(IdentityCurve.eval(f32::NAN), 0.0);
    let mut image = rgb_image(USize2::new(1, 1), [vec![f32::NAN], vec![0.2], vec![0.2]]);
    Stretch {
        method: StretchMethod::Ghs {
            black_point: 0.0,
            strength: 1.386_294,
            local_intensity: 1.0,
            symmetry_point: 0.5,
            shadow_protection: 0.2,
            highlight_protection: 0.8,
        },
        color: ColorMode::ColorPreserving,
    }
    .apply(&mut image)
    .unwrap();
    for channel in 0..3 {
        assert_eq!(image.channel(channel).pixels(), &[0.0], "channel {channel}");
    }
}

/// Over half the samples at one value give a MAD of 0, and an auto stretch still places them on its
/// target: 60 of 0.08 beside 20 of 0.07 and 20 of 0.6. The spread they lack is the image's
/// quantization σ where it states one, else 0.001. One value throughout is flat and refused, and a
/// flat channel beside two that are not leaves a color stretch its background.
#[test]
fn a_background_without_a_measured_spread_is_still_placed() {
    let size = USize2::new(10, 10);
    let plane: Vec<f32> = [(60, 0.08), (20, 0.07), (20, 0.6)]
        .into_iter()
        .flat_map(|(count, value)| iter::repeat_n(value, count))
        .collect();
    let sigma_of = |image: &LinearImage, channel: usize| {
        let facts = &image.metadata.derived;
        let bg = Bg::of_channel(image.samples(), channel, image.flags(), facts);
        bg.unwrap().sigma
    };
    let mut image = mono_image(size, plane.clone());
    assert_eq!(sigma_of(&image, 0), 0.001);
    image.metadata.derived.set_quantization_sigma(Some(3e-4));
    assert_eq!(sigma_of(&image, 0), 3e-4);
    for stretch in [Stretch::auto_stf(), Stretch::auto_asinh()] {
        let mut image = mono_image(size, plane.clone());
        stretch.apply(&mut image).unwrap();
        assert_close!(image.channel(0).pixels()[0], 0.25, 1e-5);

        let mut flat = mono_image(size, vec![0.08; 100]);
        match stretch.apply(&mut flat) {
            Err(OpError::Flat { value }) => assert_eq!(value, 0.08),
            other => panic!("{other:?}"),
        }

        let mut color = rgb_image(size, [plane.clone(), plane.clone(), vec![0.0; 100]]);
        assert_eq!(sigma_of(&color, 2), 0.0);
        stretch.apply(&mut color).unwrap();
        assert!(color.channel(0).pixels()[0] > 0.0);
        assert_eq!(color.channel(2).pixels()[0], 0.0);
    }
}
