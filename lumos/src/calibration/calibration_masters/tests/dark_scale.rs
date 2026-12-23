//! The dark's scale, fitted per light on the defect map's hot pixels.

use common::CancelToken;
use common::Libm;

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::dark_scale::{DarkScale, DarkScaleSource};
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::internals::cfa::{constant_cfa, make_cfa};
use crate::internals::test_rng::TestRng;
use common::USize2;
use glam::USizeVec2;

const SIZE: USize2 = USize2::new(256, 256);
const BIAS: f32 = 0.0625;
/// The dark current every pixel has, which the ring's plane takes out of both excesses.
const DARK_CURRENT: f32 = 0.004;
/// The light's read and shot noise, Gaussian.
const LIGHT_NOISE: f32 = 0.002;

/// A master dark and its hot pixels: each one's position and true excess.
#[derive(Debug)]
struct HotDark {
    dark: CfaImage,
    hot: Vec<(USizeVec2, f32)>,
}

/// A bias-removed master dark of 300 s at −10 °C, `count` hot pixels on a 16-px grid 8 px in from
/// every edge, so each has its whole ring, with excesses evenly from 0.02 to 0.32. The last
/// `saturated` read 0.002 short of it, flagged saturated: a level the sensor clipped just below the
/// excess.
fn dark(count: usize, saturated: usize) -> HotDark {
    let hot: Vec<(USizeVec2, f32)> = (0..count)
        .map(|k| {
            let pos = USizeVec2::new(8 + 16 * (k % 16), 8 + 16 * (k / 16));
            (pos, 0.02 + 0.3 * k as f32 / 255.0)
        })
        .collect();
    let mut pixels = vec![DARK_CURRENT; SIZE.pixel_count()];
    for &(pos, excess) in &hot {
        pixels[SIZE.idx_of(pos)] += excess;
    }
    let clipped: Vec<usize> = hot[count - saturated..]
        .iter()
        .map(|&(pos, _)| SIZE.idx_of(pos))
        .collect();
    for &idx in &clipped {
        pixels[idx] -= 0.002;
    }
    let mut dark = make_cfa(SIZE, pixels, CfaType::Mono);
    dark.set_flags(PixelFlags::from_fn(SIZE, |idx| {
        if clipped.contains(&idx) {
            QualityFlags::SATURATED
        } else {
            QualityFlags::default()
        }
    }));
    dark.metadata.header.exposure_time = Some(300.0);
    dark.metadata.header.ccd_temp = Some(-10.0);
    dark.metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    HotDark { dark, hot }
}

/// A light of `exposure` s at `temperature` °C whose dark signal is `scale` times the dark's.
#[derive(Debug, Clone, Copy)]
struct Light {
    scale: f32,
    starred: usize,
    exposure: f64,
    temperature: f64,
}

impl Light {
    /// The light over the dark's `hot` pixels, on a sky that slopes along both axes, a star of
    /// amplitude 0.2 and σ 1 px on each of the first `starred` of them, and Gaussian noise.
    fn render(self, hot: &[(USizeVec2, f32)]) -> CfaImage {
        let Self {
            scale,
            starred,
            exposure,
            temperature,
        } = self;
        let mut rng = TestRng::new(27);
        let mut pixels: Vec<f32> = (0..SIZE.pixel_count())
            .map(|idx| {
                let point = SIZE.point_of(idx);
                let sky = 0.1 + 2e-4 * point.x as f32 + 1e-4 * point.y as f32;
                BIAS + scale * DARK_CURRENT + sky + LIGHT_NOISE * rng.next_gaussian_f32()
            })
            .collect();
        for &(pos, excess) in hot {
            pixels[SIZE.idx_of(pos)] += scale * excess;
        }
        for &(centre, _) in &hot[..starred] {
            for dy in -3i32..=3 {
                for dx in -3i32..=3 {
                    let at = USizeVec2::new(
                        centre.x.wrapping_add_signed(dx as isize),
                        centre.y.wrapping_add_signed(dy as isize),
                    );
                    pixels[SIZE.idx_of(at)] +=
                        0.2 * (-((dx * dx + dy * dy) as f32) / 2.0).libm_exp();
                }
            }
        }
        let mut light = make_cfa(SIZE, pixels, CfaType::Mono);
        light.metadata.header.exposure_time = Some(exposure);
        light.metadata.header.ccd_temp = Some(temperature);
        light
    }
}

fn masters(dark: CfaImage) -> CalibrationMasters {
    CalibrationMasters::from_images(
        CalibrationSet {
            dark: Some(dark),
            bias: Some(constant_cfa(SIZE, BIAS, CfaType::Mono)),
            ..CalibrationSet::default()
        },
        SigmaThreshold::new(5.0).unwrap(),
        &CancelToken::never(),
    )
    .unwrap()
}

/// 256 hot pixels, 10 under stars, and the 5 brightest read 0.002 short in the dark and flagged
/// saturated there, which the masters impose on the light as no measurement, so the fit leaves
/// them out: their residuals, `0.002·k` ≈ 0.003, are half the clip's 3σ ≈ 0.006, so only the
/// flags keep them out. The fit recovers the scale the light's dark signal was made with, 1.37 at
/// the dark's own temperature and 1.42 for a light 3 °C warmer, whatever the (agreeing) exposures
/// say. The 10 starred pixels stand 0.2 above the line, a hundred times the noise, and are
/// clipped: at most 241 are kept, and a 3σ clip of Gaussian residuals takes about 0.27% of those,
/// 0.7 on average. A starred pixel kept would pull the slope by `Σ d·0.2 / Σd²` ≈
/// 10 · 0.025 · 0.2 / 9.1 ≈ 0.0055, past the bound below, so the bound shows them clipped.
///
/// The light's excess at a hot pixel is its noise plus the noise of its ring's plane, an intercept
/// over 168 photosites: `σ·√(1 + 1/168)`. Through the origin the slope's error is that over `√Σd²`,
/// so the fitted scale lies within 3 of those of the true one, and the error the fit reports, from
/// the MAD of about 240 residuals, within 20% of it: the MAD's own spread at that count is about
/// 6%.
#[test]
fn the_fit_recovers_the_scale_of_the_lights_dark_signal() {
    let HotDark { dark, hot } = dark(256, 5);
    let masters = masters(dark);
    for (scale, temperature) in [(1.37f32, -10.0), (1.42, -7.0)] {
        let mut light = Light {
            scale,
            starred: 10,
            exposure: 300.0,
            temperature,
        }
        .render(&hot);
        let outcome = masters.calibrate(&mut light).unwrap();
        let Some(DarkScale {
            factor,
            source:
                DarkScaleSource::Fitted {
                    pixels,
                    standard_error,
                },
        }) = outcome.dark.scale()
        else {
            panic!("expected a fitted scale, got {:?}", outcome.dark);
        };
        assert!((235..=241).contains(&pixels), "{scale}: {pixels} kept");
        let energy: f64 = hot[10..251]
            .iter()
            .map(|&(_, excess)| f64::from(excess).libm_powi(2))
            .sum();
        let derived = f64::from(LIGHT_NOISE) * (1.0 + 1.0 / 168.0f64).sqrt() / energy.sqrt();
        assert!(
            (factor - f64::from(scale)).abs() <= 3.0 * derived,
            "{factor} against {scale} ± 3·{derived}"
        );
        assert!(
            (0.8..=1.2).contains(&(standard_error / derived)),
            "{standard_error} against {derived}"
        );
        assert_eq!(
            outcome
                .dark
                .comparison()
                .and_then(|dark| dark.temperature_difference)
                .is_some(),
            temperature != -10.0
        );
    }
}

/// With 19 hot pixels, one fewer than the 20 whose residuals measure a fit's precision, the dark
/// is scaled by the exposures — 300 s over 300 s, then 750 s over 300 s — and the outcome says how
/// many pixels the fit had.
#[test]
fn too_few_hot_pixels_fall_back_to_the_exposures() {
    let HotDark { dark, hot } = dark(19, 0);
    let masters = masters(dark);
    for (exposure, ratio) in [(300.0, 1.0), (750.0, 2.5)] {
        let mut light = Light {
            scale: 1.0,
            starred: 0,
            exposure,
            temperature: -10.0,
        }
        .render(&hot);
        assert_eq!(
            masters.calibrate(&mut light).unwrap().dark.scale(),
            Some(DarkScale {
                factor: ratio,
                source: DarkScaleSource::Exposure { fit_pixels: 19 },
            })
        );
    }
}

/// A sensor with a dense warm population keeps the dark's scale. A fifth of its photosites carry an
/// exponential excess of mean 10 e⁻, under a dark of 15 frames of 3 e⁻ read noise and a light of the
/// same dark current on a sky of 100 e⁻. The dark's rings drop warm pixels the light's noise hides,
/// so levels clipped apart read 0.961 for this light's scale of 1. On the same photosites they
/// leave 0.994 with a scatter of 0.003 over seeds.
#[test]
fn a_dense_warm_population_keeps_the_scale() {
    const UNITS_PER_ELECTRON: f32 = 1.0 / 65_536.0;
    let size = USize2::new(1024, 1024);
    let mut rng = TestRng::new(6);
    let warm: Vec<f32> = (0..size.pixel_count())
        .map(|_| {
            if rng.next_f32() < 0.2 {
                -10.0 * (1.0 - rng.next_f32()).libm_ln()
            } else {
                0.0
            }
        })
        .collect();
    let mut frame = |sky: f32, frames: f32| -> Vec<f32> {
        warm.iter()
            .map(|&excess| {
                let level = sky + excess;
                let noise = ((level + 9.0) / frames).sqrt();
                (level + noise * rng.next_gaussian_f32()) * UNITS_PER_ELECTRON
            })
            .collect()
    };
    let mut dark = make_cfa(size, frame(0.0, 15.0), CfaType::Mono);
    dark.metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    let mut light = make_cfa(size, frame(100.0, 1.0), CfaType::Mono);
    let masters = CalibrationMasters::from_images(
        CalibrationSet {
            dark: Some(dark),
            ..CalibrationSet::default()
        },
        SigmaThreshold::DEFAULT,
        &CancelToken::never(),
    )
    .unwrap();
    let scale = masters.calibrate(&mut light).unwrap().dark.scale().unwrap();
    assert!(
        matches!(scale.source, DarkScaleSource::Fitted { .. }),
        "{scale:?}"
    );
    assert!((scale.factor - 1.0).abs() < 0.01, "{scale:?}");
}
