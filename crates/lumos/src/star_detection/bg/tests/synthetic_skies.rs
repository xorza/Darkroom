//! Background estimation on rendered skies under stars and camera noise, each saved as its input,
//! background and residual images for inspection.

use common::Buffer2;
use glam::Vec2;

use crate::internals::init_tracing;
use crate::internals::synthetic::bg_map;
use crate::internals::synthetic::bgs::{Gradient, NebulaConfig, Vignette};
use crate::internals::synthetic::scene::BgField;
use crate::internals::visual::{ToneMap, save};
use crate::math::statistics;
use crate::star_detection::star_detection_config::bg_config::BgConfig;
use crate::star_detection::tests::Scenario;

/// Each sky against the truth it was rendered from, in three parts.
///
/// The estimate of the bare sky (no stars, no noise) differs from the truth only by what the
/// tile mesh cannot follow: nothing on a plane (to 8ε of the largest value), and on a curved sky
/// the smoothing of its curvature at the 64-px tile scale, pinned at its measured size (vignette
/// 0.05007, nebula 0.2009).
///
/// Camera noise then moves the estimate from the bare sky's by the sampling scatter of each tile's
/// sky: the Pearson mode `2.5·median − 1.5·mean` of N Gaussian samples of spread σ scatters by
/// `√(6.25·π/2 + 2.25 − 7.5)·σ/√N` = 2.14σ/√N, with N = 1024 samples and σ the estimate's own map
/// (which carries the sky's spread across each tile as well as the noise). Five of those bound the
/// largest move between the outer tiles' centres. Past them the end cubics continue 31.5 px, which
/// weighs the four tiles of a row by 1.592, −0.716, 0.149 and −0.025: a scatter of 1.75 tiles' an
/// axis, 3.07 in a corner.
///
/// The stars then move it once more, by what the clip about each tile's plane leaves of their
/// wings, pinned at its measured size on each sky.
#[test]
fn rendered_skies_are_recovered() {
    #[derive(Debug)]
    struct Case {
        name: &'static str,
        sky: BgField,
        star_count: usize,
        /// `None` on a plane, held to rounding.
        model_error: Option<f32>,
        star_move: f32,
    }

    init_tracing();
    let cases = [
        Case {
            name: "uniform",
            sky: BgField::Uniform { level: 0.15 },
            star_count: 30,
            model_error: None,
            star_move: 0.000_336,
        },
        Case {
            name: "gradient",
            sky: BgField::Gradient(Gradient {
                start: 0.05,
                end: 0.25,
                angle: 0.0,
            }),
            star_count: 30,
            model_error: None,
            star_move: 0.000_246,
        },
        Case {
            name: "vignette",
            sky: BgField::Vignette(Vignette {
                center: 0.2,
                edge: 0.05,
                falloff: 2.0,
            }),
            star_count: 30,
            model_error: Some(0.050_07),
            star_move: 0.000_659,
        },
        Case {
            name: "nebula",
            sky: BgField::Nebula(NebulaConfig {
                center: Vec2::splat(0.5),
                radius: 0.3,
                amplitude: 0.3,
                softness: 2.0,
                aspect_ratio: 1.2,
                angle: 0.3,
            }),
            star_count: 40,
            model_error: Some(0.2009),
            star_move: 0.001_363,
        },
    ];
    let config = BgConfig::default();
    for case in cases {
        let pixels = Scenario {
            star_count: case.star_count,
            bg: case.sky.clone(),
            ..Default::default()
        }
        .frame()
        .image
        .channel(0)
        .clone();
        let size = pixels.size();
        let truth = case.sky.render(size);
        let bare = bg_map::estimate(&truth, &config);
        let bg = bg_map::estimate(&pixels, &config);
        let noise_only = Scenario {
            star_count: 0,
            bg: case.sky.clone(),
            ..Default::default()
        }
        .frame()
        .image
        .channel(0)
        .clone();
        let noisy = bg_map::estimate(&noise_only, &config);

        let residual = Buffer2::new(
            size,
            pixels
                .iter()
                .zip(bg.bg.plane().iter())
                .map(|(&p, &sky)| (p - sky).max(0.0))
                .collect(),
        );
        for (suffix, image) in [
            ("input", &pixels),
            ("background", &bg.bg.plane()),
            ("subtracted", &residual),
        ] {
            save(
                image,
                &format!("synthetic_starfield/stage_bg_{}_{suffix}", case.name),
                ToneMap::Clamp,
            );
        }

        let largest = |values: &mut dyn Iterator<Item = f32>| values.fold(0.0f32, f32::max);
        let model = largest(
            &mut bare
                .bg
                .plane()
                .iter()
                .zip(&truth)
                .map(|(a, b)| (a - b).abs()),
        );
        let model_bound = case
            .model_error
            .unwrap_or_else(|| 8.0 * f32::EPSILON * largest(&mut truth.iter().copied()));
        assert!(
            model <= model_bound,
            "{}: the bare sky's estimate is {model} off the truth, past {model_bound}",
            case.name
        );

        let mut spread = noisy.sky.noise.plane().into_vec();
        let sigma = statistics::median_mut(&mut spread);
        let tile_bound = 5.0 * 2.14 * sigma / 32.0;
        let (moved, still) = (noisy.bg.plane(), bare.bg.plane());
        let (mut inner, mut outer) = (0.0f32, 0.0f32);
        for (idx, (a, b)) in moved.iter().zip(still.iter()).enumerate() {
            let at = size.point_of(idx);
            let between_centres =
                (32..size.width - 32).contains(&at.x) && (32..size.height - 32).contains(&at.y);
            let largest = if between_centres {
                &mut inner
            } else {
                &mut outer
            };
            *largest = largest.max((a - b).abs());
        }
        assert!(
            inner <= tile_bound,
            "{}: noise moves the sky by {inner}, past {tile_bound}",
            case.name
        );
        assert!(
            outer <= 3.07 * tile_bound,
            "{}: noise moves the sky by {outer} at the edges, past {}",
            case.name,
            3.07 * tile_bound
        );

        let star_move = largest(
            &mut bg
                .bg
                .plane()
                .iter()
                .zip(noisy.bg.plane().iter())
                .map(|(a, b)| (a - b).abs()),
        );
        assert!(
            star_move <= case.star_move,
            "{}: the stars move the sky by {star_move}, past {}",
            case.name,
            case.star_move
        );
    }
}
