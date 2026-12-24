//! Non-linear **stretching**: map a linear, stacked image (faint signal just above a near-black
//! background, stars 10⁴–10⁵× brighter) to a display image with strong contrast across that range.
//!
//! Input is linear and **already in the pipeline's `[0, 1]` domain**; the decoders decide a frame's
//! scale (see [`crate::FitsFloatScale`]) and nothing here measures the frame's own range.
//! Excursions outside the domain are expected (calibration leaves negative pixels, stacked stars
//! exceed 1), so every curve clamps its output to `[0, 1]`. A NaN sample shows as black.
//!
//! Every curve first moves its black point to 0 and keeps white at 1, `(x − black) / (1 − black)`.
//! The automatic methods put it `shadow_sigmas` normalized MADs below the median, PixInsight
//! AutoSTF's black point; an explicit curve takes it as a parameter.
//!
//! Three curve families:
//! - **STF / MTF auto-stretch** (PixInsight/Siril): the Midtones Transfer Function
//!   `MTF(m,x) = (m−1)x / ((2m−1)x − m)`, a rational (Möbius) curve, *not* a gamma curve. The
//!   midtones `m` puts the median on the target.
//! - **Normalized arcsinh** (Lupton et al. 2004): `f(x) = asinh(x/β) / asinh(1/β)`, linear near
//!   black and logarithmic in the highlights, with `β` chosen automatically from the background.
//! - **Generalized Hyperbolic Stretch (GHS)**: an explicit curve, a hyperbolic base mirrored about
//!   a symmetry point with linear shadow/highlight protection, spanning the
//!   exponential/logarithmic/hyperbolic family via one parameter `b` (`b ≈ −1.4` ≈ arcsinh).
//!
//! All default to **color-preserving** application: the curve runs on the combined intensity
//! `I = (r+g+b)/3` and every channel is scaled by `f(I)/I`, so hue and star color are kept. The
//! ratio is formed after the black point, as Lupton et al. and PixInsight's ArcsinhStretch form
//! it. A per-channel stretch instead ties an object's color to its brightness and burns bright
//! star cores toward white.

use std::fmt;

use arrayvec::ArrayVec;
use common::IntrospectEnum;
use common::Libm;
use common::par;
use rayon::prelude::*;

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::image::SAMPLES_PER_BLOCK;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image_ops::error::OpError;
use crate::image_ops::stretch::simd::{
    AsinhOf, GhsBaseOf, GhsSlopeOf, ToneColorPreserve, TonePlane, VectorTone,
};
use crate::math::statistics::median_mad::MedianMad;
use ::simd::Kernel;

mod simd;

/// A curve an automatic stretch fits to the background it measures.
///
/// `type_id` is this enum's identity to an introspecting consumer; that
/// consumer stores it, so it is fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(
    type_id = "722f7047-a6fc-4538-abd7-8af5fd1ee0ff",
    name = "Stretch Method"
)]
pub enum AutoStretch {
    /// Normalized arcsinh, its softening `β` the one that puts the background on the target.
    #[config(label = "Auto Asinh")]
    Asinh,
    /// The Screen Transfer Function: an MTF whose midtones balance does.
    #[config(label = "Auto STF")]
    Stf,
}

impl fmt::Display for AutoStretch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stf => "auto STF",
            Self::Asinh => "auto asinh",
        })
    }
}

/// Which stretch curve to apply, and how its parameters are chosen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StretchMethod {
    /// `curve` after a black point at `median − shadow_sigmas·σ` (σ the normalized MAD), fitted so
    /// that the rescaled median lands on `target_bg`.
    Auto {
        curve: AutoStretch,
        shadow_sigmas: f32,
        target_bg: f32,
    },
    /// Normalized arcsinh after `black_point`, with an explicit softening `β` (smaller = stronger
    /// stretch).
    Asinh { black_point: f32, beta: f32 },
    /// Generalized Hyperbolic Stretch after `black_point`. `d` is the stretch strength (0 =
    /// identity); `b` selects the curve family (`0` exponential, `b < 0` logarithmic-like with
    /// `b ≈ −1.4` ≈ asinh, `b > 0` hyperbolic); `sp` is the symmetry point (most contrast);
    /// `lp`/`hp` are the shadow/highlight protection points (linear outside them).
    Ghs {
        black_point: f32,
        d: f32,
        b: f32,
        sp: f32,
        lp: f32,
        hp: f32,
    },
}

/// How a stretch curve is applied across the channels of a color image. No effect on a mono
/// image.
///
/// `type_id` is this enum's identity to an introspecting consumer; that
/// consumer stores it, so it is fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "ca1be21f-2096-410c-8bc2-33e96d9b12be")]
pub enum ColorMode {
    /// Stretch the combined intensity `I = (r+g+b)/3` and scale each channel by `f(I)/I`.
    /// Preserves hue and star color; recommended for a final image.
    ColorPreserving,
    /// Stretch each channel independently. An **auto** method derives each channel's parameters
    /// from its own statistics, which neutralizes the background but ties color to brightness; an
    /// explicit method applies the same curve to every channel. For a quick screen preview.
    PerChannel,
}

impl StretchMethod {
    /// The background level the automatic presets place the median on: PixInsight AutoSTF's.
    pub const AUTO_TARGET_BG: f32 = 0.25;
    /// How many normalized MADs below the median the automatic presets put the black point:
    /// PixInsight AutoSTF's shadows clipping, −2.8.
    pub const AUTO_SHADOW_SIGMAS: f32 = 2.8;

    /// `curve` at the automatic presets' black point and target.
    pub const fn auto(curve: AutoStretch) -> Self {
        Self::Auto {
            curve,
            shadow_sigmas: Self::AUTO_SHADOW_SIGMAS,
            target_bg: Self::AUTO_TARGET_BG,
        }
    }
}

/// A stretch to apply to a stacked image. Output is always clamped to `[0, 1]`.
#[derive(Debug, Clone, Copy)]
pub struct Stretch {
    pub method: StretchMethod,
    pub color: ColorMode,
}

impl Stretch {
    /// Color-preserving normalized-arcsinh auto-stretch — the recommended best-quality default.
    pub const fn auto_asinh() -> Self {
        Self {
            method: StretchMethod::auto(AutoStretch::Asinh),
            color: ColorMode::ColorPreserving,
        }
    }

    /// Color-preserving STF (MTF) auto-stretch — the standard automatic "screen stretch".
    pub const fn auto_stf() -> Self {
        Self {
            method: StretchMethod::auto(AutoStretch::Stf),
            color: ColorMode::ColorPreserving,
        }
    }

    /// Apply this non-linear stretch to a stacked image in place.
    ///
    /// # Errors
    /// [`OpError::Config`] on out-of-range parameters, [`OpError::NoData`] when an auto method
    /// finds every pixel a fill, and [`OpError::UnreachableBg`] when it cannot place the measured
    /// background on its target. The image is unchanged on error.
    pub fn apply(&self, image: &mut LinearImage) -> Result<(), OpError> {
        self.validate()?;
        match self.color {
            ColorMode::ColorPreserving => {
                let curve = Curve::of(self.method, || Bg::of_image(image))?;
                apply_color_preserving_image(image, curve);
            }
            ColorMode::PerChannel => apply_per_channel_image(image, self.method)?,
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), InvalidConfigField> {
        match self.method {
            StretchMethod::Auto {
                curve: _,
                shadow_sigmas,
                target_bg,
            } => {
                ConfigField::new("shadow_sigmas", shadow_sigmas)
                    .finite_and("finite and non-negative", |value| value >= 0.0)?;
                ensure_target_bg(target_bg)
            }
            StretchMethod::Asinh { black_point, beta } => {
                ensure_black_point(black_point)?;
                ConfigField::new("asinh beta", beta)
                    .finite_and("finite and positive", |value| value > 0.0)
            }
            StretchMethod::Ghs {
                black_point,
                d,
                b,
                sp,
                lp,
                hp,
            } => {
                ensure_black_point(black_point)?;
                ConfigField::new("ghs d", d)
                    .finite_and("finite and non-negative", |value| value >= 0.0)?;
                ConfigField::new("ghs b", b).finite()?;
                ConfigField::new("ghs sp", sp)
                    .finite_and("finite and in [0, 1]", |value| (0.0..=1.0).contains(&value))?;
                ConfigField::new("ghs lp", lp).must_be_against(
                    "in [0, sp]",
                    sp,
                    (0.0..=sp).contains(&lp),
                )?;
                ConfigField::new("ghs hp", hp).must_be_against(
                    "in [sp, 1]",
                    sp,
                    (sp..=1.0).contains(&hp),
                )
            }
        }
    }
}

impl Default for Stretch {
    fn default() -> Self {
        Self::auto_asinh()
    }
}

fn ensure_target_bg(t: f32) -> Result<(), InvalidConfigField> {
    ConfigField::new("target_background", t)
        .finite_and("finite and in (0, 1)", |value| value > 0.0 && value < 1.0)
}

/// A black point at white leaves no range to map.
fn ensure_black_point(black: f32) -> Result<(), InvalidConfigField> {
    ConfigField::new("black_point", black)
        .finite_and("finite and in [0, 1)", |value| (0.0..1.0).contains(&value))
}

/// Per-channel stretch: each channel gets its own auto curve from its own statistics (explicit
/// methods share one curve), applied to its own plane. Every curve is built before any channel is
/// written, so an unreachable background leaves the whole image untouched.
fn apply_per_channel_image(image: &mut LinearImage, method: StretchMethod) -> Result<(), OpError> {
    let mut curves = ArrayVec::<Curve, 3>::new();
    for channel in 0..image.channel_count() {
        curves.push(Curve::of(method, || Bg::of_channel(image, channel))?);
    }
    for (plane, curve) in image.planes_mut(Edit::Rescales).zip(curves) {
        apply_curve_plane(plane.pixels_mut(), curve);
    }
    Ok(())
}

/// The black point a curve moves to 0 first, keeping white at 1: `(x − black) / (1 − black)`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BlackPoint {
    black: f32,
    inv_range: f32,
}

impl BlackPoint {
    fn new(black: f32) -> Self {
        debug_assert!((0.0..1.0).contains(&black), "black point {black}");
        Self {
            black,
            inv_range: 1.0 / (1.0 - black),
        }
    }

    #[inline]
    fn rescale(self, x: f32) -> f32 {
        (x - self.black) * self.inv_range
    }
}

/// The background an automatic method measures: its median and its spread in Gaussian units.
#[derive(Debug, Clone, Copy)]
struct Bg {
    median: f32,
    sigma: f32,
}

impl Bg {
    fn of_channel(image: &LinearImage, channel: usize) -> Result<Self, OpError> {
        let mut samples = image.statistic_values(channel);
        if samples.is_empty() {
            return Err(OpError::NoData);
        }
        let measured = MedianMad::of_mut(&mut samples);
        Ok(Self {
            median: measured.median,
            sigma: measured.sigma(),
        })
    }

    /// The channels' own, on average, as Siril links its screen stretch
    /// (`find_linked_midtones_balance`). Refused: the background of the combined intensity, whose
    /// noise is √3 below a channel's, so a black point `n` of its σ under the sky clips a color's
    /// noise at `n/√3` of its own: 5 % of a channel's sky at 2.8, each such pixel a saturated color.
    fn of_image(image: &LinearImage) -> Result<Self, OpError> {
        let count = image.channel_count();
        let channels = (0..count)
            .map(|channel| Self::of_channel(image, channel))
            .collect::<Result<ArrayVec<Self, 3>, OpError>>()?;
        let mean = |value: fn(&Self) -> f32| channels.iter().map(value).sum::<f32>() / count as f32;
        Ok(Self {
            median: mean(|bg| bg.median),
            sigma: mean(|bg| bg.sigma),
        })
    }

    /// `curve` for this background.
    fn auto_curve(
        self,
        curve: AutoStretch,
        shadow_sigmas: f32,
        target: f32,
    ) -> Result<Curve, OpError> {
        let unreachable = || OpError::UnreachableBg {
            method: curve,
            median: self.median,
            target,
        };
        let bg = AutoBg::new(self, shadow_sigmas, unreachable)?;
        let tone = match curve {
            AutoStretch::Stf => MtfCurve::new(bg.rescaled, target).map(Tone::Mtf),
            AutoStretch::Asinh => {
                solve_asinh_beta(bg.rescaled, target).map(|beta| Tone::Asinh(AsinhCurve::new(beta)))
            }
        };
        Ok(Curve {
            black: bg.black,
            tone: tone.ok_or_else(unreachable)?,
        })
    }
}

/// An automatic method's black point and the background median after it.
#[derive(Debug, Clone, Copy)]
struct AutoBg {
    black: BlackPoint,
    rescaled: f32,
}

impl AutoBg {
    /// The black point `shadow_sigmas` σ below the median, held at 0 from below. `unreachable`
    /// when the black point reaches white or the median sits at or below it or at white.
    fn new(
        bg: Bg,
        shadow_sigmas: f32,
        unreachable: impl FnOnce() -> OpError,
    ) -> Result<Self, OpError> {
        let Bg { median, sigma } = bg;
        let black = (median - shadow_sigmas * sigma).max(0.0);
        if black >= 1.0 {
            return Err(unreachable());
        }
        let black = BlackPoint::new(black);
        let rescaled = black.rescale(median);
        if !(rescaled > 0.0 && rescaled < 1.0) {
            return Err(unreachable());
        }
        Ok(Self { black, rescaled })
    }
}

#[derive(Debug, Clone, Copy)]
struct MtfCurve {
    midtones: f32,
}

impl MtfCurve {
    /// The curve that puts the rescaled `median` on `target`; `None` when its midtones balance
    /// rounds to 0 or 1, where the MTF takes every value between to one output.
    fn new(median: f32, target: f32) -> Option<Self> {
        // MTF is its own inverse in `m`: MTF(MTF(t, x0), x0) = t, so the midtones that map the
        // rescaled median onto the target is MTF(target, median).
        let midtones = mtf(target, median);
        (midtones > 0.0 && midtones < 1.0).then_some(Self { midtones })
    }
}

/// Normalized arcsinh: `asinh(x · inv_beta) · inv_norm`, clamped to `[0, 1]` by its kernels. The
/// curve, its norm and the solver's softening all take `asinh` by the kernels' steps
/// ([`AsinhOf`]): `x = 1` maps to 1 within ε, and a background lands on its target to the
/// solver's resolution.
#[derive(Debug, Clone, Copy)]
struct AsinhCurve {
    inv_beta: f32,
    inv_norm: f32,
}

impl AsinhCurve {
    fn new(beta: f32) -> Self {
        debug_assert!(
            beta > 0.0,
            "asinh softening beta must be positive, got {beta}"
        );
        let inv_beta = 1.0 / beta;
        Self {
            inv_beta,
            inv_norm: 1.0 / AsinhOf(inv_beta).dispatch(),
        }
    }

    fn curved(self, x: f32) -> f32 {
        AsinhOf(x * self.inv_beta).dispatch() * self.inv_norm
    }
}

/// The parameters of a Generalized Hyperbolic Stretch: strength `d`, family `b`, symmetry point
/// `sp`, and shadow and highlight protection points `lp` and `hp`.
#[derive(Debug, Clone, Copy)]
struct GhsShape {
    d: f32,
    b: f32,
    sp: f32,
    lp: f32,
    hp: f32,
}

impl GhsShape {
    /// The base hyperbolic function `T(u)` for `u ≥ 0`, by the kernels' steps.
    fn base(self, u: f32) -> f32 {
        GhsBaseOf { shape: self, u }.dispatch()
    }

    /// The derivative `T'(u)` of [`Self::base`], by the kernels' steps.
    fn base_slope(self, u: f32) -> f32 {
        GhsSlopeOf { shape: self, u }.dispatch()
    }
}

/// Generalized Hyperbolic Stretch: the base curve [`GhsShape::base`] mirrored about `sp`, with
/// linear shadow (`< lp`) and highlight (`> hp`) protection, normalized to map `[0, 1] → [0, 1]`.
/// C¹ and monotonic. Four base evaluations are precomputed; the kernels do one per sample.
#[derive(Debug, Clone, Copy)]
struct GhsCurve {
    shape: GhsShape,
    /// `T(sp − lp)` / `T'(sp − lp)` — the shadow tail's intercept and slope.
    t_sp_lp: f32,
    tp_sp_lp: f32,
    /// `T(hp − sp)` / `T'(hp − sp)` — the highlight tail's intercept and slope.
    t_hp_sp: f32,
    tp_hp_sp: f32,
    /// `t0 = T1(0)` (raw output at 0); `inv_range = 1 / (T4(1) − T1(0))`.
    t0: f32,
    inv_range: f32,
}

impl GhsCurve {
    /// The curve of `shape`; `None` where it is the identity: `d = 0`, or a `d` so small that the
    /// curve's range underflows.
    fn new(shape: GhsShape) -> Option<Self> {
        let GhsShape { d, sp, lp, hp, .. } = shape;
        let t_sp_lp = shape.base(sp - lp);
        let tp_sp_lp = shape.base_slope(sp - lp);
        let t_hp_sp = shape.base(hp - sp);
        let tp_hp_sp = shape.base_slope(hp - sp);
        let t0 = -lp * tp_sp_lp - t_sp_lp; // T1(0)
        let t1 = (1.0 - hp) * tp_hp_sp + t_hp_sp; // T4(1)
        if d == 0.0 || !(t1 - t0).is_normal() {
            return None;
        }
        Some(Self {
            shape,
            t_sp_lp,
            tp_sp_lp,
            t_hp_sp,
            tp_hp_sp,
            t0,
            inv_range: 1.0 / (t1 - t0),
        })
    }
}

/// The curve chosen for a stretch: its black point, then its tone curve. The tone is matched once
/// and then runs a monomorphized loop, never re-decided per pixel.
#[derive(Debug, Clone, Copy)]
struct Curve {
    black: BlackPoint,
    tone: Tone,
}

impl Curve {
    /// The curve of `method`, an automatic one for the background `bg` measures.
    fn of(
        method: StretchMethod,
        bg: impl FnOnce() -> Result<Bg, OpError>,
    ) -> Result<Self, OpError> {
        Ok(match method {
            StretchMethod::Auto {
                curve,
                shadow_sigmas,
                target_bg,
            } => bg()?.auto_curve(curve, shadow_sigmas, target_bg)?,
            StretchMethod::Asinh { black_point, beta } => Self {
                black: BlackPoint::new(black_point),
                tone: Tone::Asinh(AsinhCurve::new(beta)),
            },
            StretchMethod::Ghs {
                black_point,
                d,
                b,
                sp,
                lp,
                hp,
            } => Self {
                black: BlackPoint::new(black_point),
                tone: GhsCurve::new(GhsShape { d, b, sp, lp, hp })
                    .map_or(Tone::Identity, Tone::Ghs),
            },
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Tone {
    /// The samples kept, clamped to `[0, 1]`: a GHS of no strength.
    Identity,
    Mtf(MtfCurve),
    Asinh(AsinhCurve),
    Ghs(GhsCurve),
}

#[derive(Debug, Clone, Copy)]
struct IdentityCurve;

/// Midtones Transfer Function: a rational (Möbius) interpolation through `(0,0)`, `(m,0.5)`,
/// `(1,1)`. `m = 0.5` is the identity; `m < 0.5` brightens midtones.
#[inline]
fn mtf(m: f32, x: f32) -> f32 {
    if x <= 0.0 {
        0.0
    } else if x >= 1.0 {
        1.0
    } else {
        ((m - 1.0) * x) / ((2.0 * m - 1.0) * x - m)
    }
}

/// Choose the arcsinh softening `β` so a background of `median` maps to `target_bg`; `None` when
/// no `β` does.
///
/// `g(β) = asinh(median/β) / asinh(1/β)` decreases monotonically in `β` from ~1 as `β → 0` to
/// `median` as `β → ∞`, so a reachable target lies in `(median, 1)`. Bisect `log₁₀ β` over
/// `[−30, 5]` (wide enough for medians down to ~1e-20), then check the result: a target past the
/// range's end converges onto the bound rather than onto the target.
fn solve_asinh_beta(median: f32, target_bg: f32) -> Option<f32> {
    if !(median > 0.0 && median < target_bg) {
        return None;
    }
    let g = |beta: f32| AsinhCurve::new(beta).curved(median);
    let (mut lo, mut hi) = (-30.0f32, 5.0f32);
    for _ in 0..60 {
        let mid = f32::midpoint(lo, hi);
        if g(10.0f32.libm_powf(mid)) > target_bg {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let beta = 10.0f32.libm_powf(f32::midpoint(lo, hi));
    // A reachable target is met to the f32 accuracy of the curve (~1e-6); one past the range's end
    // misses by far more.
    ((g(beta) - target_bg).abs() <= 1e-4).then_some(beta)
}

fn apply_curve_plane(plane: &mut [f32], curve: Curve) {
    match curve.tone {
        Tone::Identity => apply_tone_plane(plane, curve.black, IdentityCurve),
        Tone::Mtf(c) => apply_tone_plane(plane, curve.black, c),
        Tone::Asinh(c) => apply_tone_plane(plane, curve.black, c),
        Tone::Ghs(c) => apply_tone_plane(plane, curve.black, c),
    }
}

/// A tone on one plane, band-parallel.
fn apply_tone_plane<T: VectorTone + Sync>(plane: &mut [f32], black: BlackPoint, curve: T) {
    par::chunks_mut(plane, SAMPLES_PER_BLOCK).for_each(|block| {
        TonePlane {
            plane: block,
            black,
            curve,
        }
        .dispatch();
    });
}

/// Color-preserving stretch. On a mono image the combined intensity is the single channel, so it
/// reduces to the curve on that plane.
fn apply_color_preserving_image(image: &mut LinearImage, curve: Curve) {
    if !image.is_rgb() {
        for plane in image.planes_mut(Edit::Rescales) {
            apply_curve_plane(plane.pixels_mut(), curve);
        }
        return;
    }
    let black = curve.black;
    match curve.tone {
        Tone::Identity => apply_color_preserving_tone(image, black, IdentityCurve),
        Tone::Mtf(c) => apply_color_preserving_tone(image, black, c),
        Tone::Asinh(c) => apply_color_preserving_tone(image, black, c),
        Tone::Ghs(c) => apply_color_preserving_tone(image, black, c),
    }
}

/// A color-preserving tone on an **RGB** image, band-parallel across the
/// three planes.
fn apply_color_preserving_tone<T: VectorTone + Sync>(
    image: &mut LinearImage,
    black: BlackPoint,
    curve: T,
) {
    image.rgb_blocks_mut(Edit::Rescales, |_, [red, green, blue]| {
        ToneColorPreserve {
            red,
            green,
            blue,
            black,
            curve,
        }
        .dispatch();
    });
}

#[cfg(test)]
mod internals {
    use crate::image::rgb::Rgb;
    use crate::image_ops::stretch::{
        AsinhCurve, BlackPoint, Curve, GhsCurve, GhsShape, IdentityCurve, MtfCurve, Tone, mtf,
    };

    /// The scalar curve the kernels are held to, on values after the black point: its output is
    /// clamped to `[0, 1]`, and a NaN's is 0.
    pub(super) trait ToneCurve: Copy + Sync {
        fn eval(&self, x: f32) -> f32;
    }

    /// `x` held to `[0, 1]`, NaN to 0 (`f32::max` takes the operand that is not NaN).
    const fn unit(x: f32) -> f32 {
        x.max(0.0).min(1.0)
    }

    /// One pixel under a color-preserving stretch: `curve` on the combined intensity, the pixel
    /// moved to it with hue kept ([`Rgb::with_intensity`]).
    pub(super) fn color_preserve_pixel(px: Rgb, black: BlackPoint, curve: &impl ToneCurve) -> Rgb {
        let px = Rgb {
            r: black.rescale(px.r),
            g: black.rescale(px.g),
            b: black.rescale(px.b),
        };
        px.with_intensity(curve.eval(px.intensity()))
    }

    impl ToneCurve for IdentityCurve {
        fn eval(&self, x: f32) -> f32 {
            unit(x)
        }
    }

    impl ToneCurve for MtfCurve {
        fn eval(&self, x: f32) -> f32 {
            mtf(self.midtones, unit(x))
        }
    }

    /// The scalar curve the kernels are held to: the kernels' `asinh`, then their scale and clamp.
    impl ToneCurve for AsinhCurve {
        fn eval(&self, x: f32) -> f32 {
            unit(self.curved(if x > 0.0 { x } else { 0.0 }))
        }
    }

    /// The scalar curve the kernels are held to: the kernels' base, the branch taken by compares.
    impl ToneCurve for GhsCurve {
        fn eval(&self, x: f32) -> f32 {
            let GhsShape { sp, lp, hp, .. } = self.shape;
            let raw = if x < lp {
                // T1: linear, tangent to the mirrored base at lp.
                self.tp_sp_lp * (x - lp) - self.t_sp_lp
            } else if x < sp {
                -self.shape.base(sp - x) // T2: mirror below sp
            } else if x < hp {
                self.shape.base(x - sp) // T3: base above sp
            } else {
                // T4: linear, tangent to the base at hp.
                self.tp_hp_sp * (x - hp) + self.t_hp_sp
            };
            unit((raw - self.t0) * self.inv_range)
        }
    }

    impl Curve {
        pub(super) fn eval(&self, x: f32) -> f32 {
            let x = self.black.rescale(x);
            match self.tone {
                Tone::Identity => IdentityCurve.eval(x),
                Tone::Mtf(c) => c.eval(x),
                Tone::Asinh(c) => c.eval(x),
                Tone::Ghs(c) => c.eval(x),
            }
        }
    }
}

#[cfg(test)]
mod tests;
