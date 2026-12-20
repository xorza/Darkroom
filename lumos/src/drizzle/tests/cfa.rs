#![expect(
    clippy::cast_sign_loss,
    reason = "test fixtures are small images, with non-negative coordinates and offsets of a few pixels"
)]

use std::f32::consts::SQRT_2;

use super::*;
use crate::combine::error::StackError;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::cfa::mosaic::Mosaic;
use crate::ingest::error::AdmissionError;
use crate::internals::cfa::{XTRANS_PATTERN, make_cfa};
use crate::internals::synthetic::camera::Camera;
use crate::internals::synthetic::metrics;
use crate::internals::synthetic::observe::{Observation, SimFrame, render};
use crate::internals::synthetic::scene::{BgField, Placement, Scatter, Scene};
use crate::internals::test_rng::TestRng;
use crate::registration::registrar::Registrar;
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::transform::TransformType;
use crate::registration::transform_model::{ModelChoice, TransformModel};
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detector::StarDetector;
use common::TempDir;
use glam::{DVec2, USizeVec2};

/// The known scene: color `color`'s value at reference pixel `(x, y)`, distinct per color and
/// pixel of a period and a multiple of 1/64 so every sum below is exact.
fn scene(color: usize, x: i64, y: i64) -> f32 {
    1.0 + color as f32 + (x * 31 + y * 17 + color as i64 * 7).rem_euclid(64) as f32 / 64.0
}

/// A mosaic drizzled at scale 1 and pixfrac 1 under whole-pixel dithers puts each photosite on one
/// output pixel whole, in its color's channel alone, so each plane reads the scene exactly where a
/// photosite of that color landed and the fill elsewhere.
///
/// Frame `k`, dithered by `d_k`, sees the scene at reference pixel `p + d_k` through photosite
/// `p`. Output pixel `o` of channel `c` gathers the `n` frames whose photosite `o − d_k` is on the
/// sensor and of color `c`: their mean is the scene's value exactly, the weight `n`, the coverage
/// `n`. RGGB under the four dithers of a period reads red and blue once and green twice inside
/// the first row and column; output pixel (0, 0) is reached only by frame 0's red photosite, so
/// its green and blue take the fill. X-Trans under nine dithers leaves pixels some color never
/// reached.
///
/// Each set runs twice: resident, and spilled to disk under a zero memory budget.
#[test]
fn a_cfa_drizzle_puts_each_photosite_in_its_color_alone() {
    const FILL: f32 = -1.0;

    let scratch = TempDir::new("cfa_drizzle_spill");
    let tiers = [
        IngestConfig::default(),
        IngestConfig {
            cache_dir: scratch.path().to_path_buf(),
            memory_override: Some(0),
            ..IngestConfig::default()
        },
    ];

    let size = USize2::new(18, 18);
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let dithers = |side: i64| -> Vec<(i64, i64)> {
        (0..side)
            .flat_map(|dy| (0..side).map(move |dx| (dx, dy)))
            .collect()
    };
    for ((cfa_type, dithers), ingest) in [
        (rggb, dithers(2)),
        (CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)), dithers(3)),
    ]
    .into_iter()
    .flat_map(|set| tiers.iter().map(move |ingest| (set.clone(), ingest)))
    {
        let color = |x: i64, y: i64| cfa_type.slot_at(USizeVec2::new(x as usize, y as usize));
        let frames = dithers
            .iter()
            .map(|&(dx, dy)| {
                let pixels = (0..size.height as i64)
                    .flat_map(|y| (0..size.width as i64).map(move |x| (x, y)))
                    .map(|(x, y)| scene(color(x, y), x + dx, y + dy))
                    .collect();
                DrizzleFrame::new(
                    make_cfa(size, pixels, cfa_type),
                    warp_of(Transform::translation(DVec2::new(dx as f64, dy as f64))),
                )
            })
            .collect();
        let config = DrizzleConfig {
            fill_value: FILL,
            stack: plain_stack(),
            ..kernel_config(Kernel::Turbo, 1.0, 1.0)
        };
        let product = config
            .drizzle_cfa_images(frames, ingest, ProgressMonitor::unattended())
            .unwrap();
        assert_eq!(
            product.report.memory.spilled_frames,
            if ingest.memory_override.is_some() {
                dithers.len() as u64
            } else {
                0
            },
            "{cfa_type:?}: the tier"
        );
        assert_eq!(
            product.cfa_type, None,
            "a drizzle is no stack of sensor frames"
        );
        let weight = product.weight.as_ref().unwrap();
        let Some(Coverage::PerPixel(coverage)) = product.coverage.as_ref() else {
            panic!("{cfa_type:?}: a mosaic's coverage is measured per channel");
        };
        let share = 1.0 / dithers.len() as f32;
        for y in 0..size.height as i64 {
            for x in 0..size.width as i64 {
                for c in 0..3 {
                    let reached = dithers
                        .iter()
                        .filter(|&&(dx, dy)| {
                            let (px, py) = (x - dx, y - dy);
                            px >= 0 && py >= 0 && color(px, py) == c
                        })
                        .count();
                    let expected = if reached > 0 {
                        (scene(c, x, y), reached as f32, reached as f32 * share)
                    } else {
                        (FILL, 0.0, 0.0)
                    };
                    let (x, y) = (x as usize, y as usize);
                    assert_eq!(
                        (
                            product.image.channel(c)[(x, y)],
                            weight.map.channel(c)[(x, y)],
                            coverage.channel(c)[(x, y)],
                        ),
                        expected,
                        "{cfa_type:?} {:?} ({x}, {y}) channel {c}: value, weight, coverage",
                        ingest.memory_override
                    );
                }
            }
        }
        if cfa_type == rggb {
            assert_eq!(weight.map.channel(0)[(0, 0)], 1.0, "red reached (0, 0)");
            assert_eq!(
                weight.map.channel(1)[(0, 0)],
                0.0,
                "green never reached (0, 0)"
            );
        }
    }
}

/// The light preset (global normalization, noise weights, σ-clipping) takes a CFA drizzle whole:
/// eight RGGB frames of a sky `level_c·(1 + x/256)` in reference pixels, levels (0.2, 0.5, 0.3),
/// white noise σ 0.002 and sub-pixel dithers, at pixfrac and scale one. A red drop is one pixel
/// wide on a lattice of two, so under a sub-pixel dither it reaches every output pixel beside its
/// photosite, and each frame shares every interior pixel of every color with the reference, which
/// the pair-by-pair normalization measures over.
///
/// Every output pixel reads the sky at its reference point to within 6σ (the combine averages
/// several samples) plus the slope over a drop's reach: a covering photosite lies within one pixel
/// on each axis, where the sky differs by `0.5·√2/256` at most.
#[test]
fn the_light_preset_combines_a_cfa_drizzle() {
    const SIGMA: f32 = 0.002;
    const FRAMES: usize = 8;

    let size = USize2::new(48, 48);
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let levels = [0.2f32, 0.5, 0.3];
    let sky = |c: usize, x: f64| levels[c] * (1.0 + x as f32 / 256.0);
    let mut rng = TestRng::new(5);
    let frames = (0..FRAMES)
        .map(|_| {
            let shift = DVec2::new(rng.next_f64() * 2.0, rng.next_f64() * 2.0);
            let pixels = (0..size.pixel_count())
                .map(|idx| {
                    let pos = USizeVec2::new(idx % size.width, idx / size.width);
                    let color = rggb.slot_at(pos);
                    sky(color, pos.x as f64 + shift.x) + SIGMA * rng.next_gaussian_f32()
                })
                .collect();
            DrizzleFrame::new(
                make_cfa(size, pixels, rggb),
                warp_of(Transform::translation(shift)),
            )
        })
        .collect();
    let config = DrizzleConfig {
        fill_value: -1.0,
        ..kernel_config(Kernel::Square, 1.0, 1.0)
    };
    let product = DrizzleConfig {
        stack: StackConfig::light(),
        ..config
    }
    .drizzle_cfa_images(
        frames,
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    )
    .unwrap();
    let bound = 6.0 * SIGMA + 0.5 * SQRT_2 / 256.0;
    let output = product.image.desc().size();
    let mut checked = 0;
    for c in 0..3 {
        let plane = product.image.channel(c);
        for y in 0..output.height {
            for x in 0..output.width {
                let value = plane[(x, y)];
                if value == -1.0 {
                    continue;
                }
                checked += 1;
                let expected = sky(c, x as f64);
                assert!(
                    (value - expected).abs() <= bound,
                    "channel {c} ({x}, {y}): {value}, sky {expected}"
                );
            }
        }
    }
    assert!(
        checked > 3 * output.pixel_count() * 9 / 10,
        "the gate filled {} of {} samples",
        3 * output.pixel_count() - checked,
        3 * output.pixel_count()
    );
}

/// Above scale 1 a normalized CFA drizzle needs no pixel shared between frames: eight RGGB frames
/// dithered by whole pixels along x, at scale 2 and pixfrac 0.8, so a frame shifted by an odd
/// pixel puts its red where the reference's green fell and shares no red pixel with it. Frames are
/// normalized one by one from their source statistics instead of pair by pair.
///
/// The scene varies along y alone, `f(y) = 1/4 + (y mod 8)/32`, with no noise, and frame `k`
/// reads `g_k·f + o_k` at power-of-2 gains and dyadic offsets. A whole-pixel shift along x leaves
/// every color's samples the same multiset, so each frame's median and spread are exactly `g_k`
/// times the reference's and its noise is 0: every norm is exact. Red and blue photosites sit on
/// a product lattice, so a drop's x-weights factor out and every frame reads the same mean over
/// source rows; normalized, each reads what frame 0 reads (all frames tie at no noise and the
/// first wins). Green alternates its columns by row, tying its mix of rows to the shift's parity,
/// so it is not compared.
///
/// The bound is rounding: a few f32 drop sums, a power-of-2 scale, a dyadic offset and an f64
/// mean, a few ulps at a level under 4, so 16 ulps of 4.
#[test]
fn a_cfa_drizzle_above_scale_one_is_normalized_frame_by_frame() {
    let size = USize2::new(32, 32);
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let scene = |y: usize| 0.25 + (y % 8) as f32 / 32.0;
    let affine = [
        (1.0f32, 0.0f32),
        (2.0, 0.125),
        (0.5, -0.0625),
        (4.0, 0.25),
        (1.0, 0.5),
        (2.0, -0.125),
        (0.5, 0.375),
        (4.0, -0.25),
    ];
    let frame = |k: usize| {
        let (gain, offset) = affine[k];
        let pixels = (0..size.pixel_count())
            .map(|idx| gain * scene(idx / size.width) + offset)
            .collect();
        DrizzleFrame::new(
            make_cfa(size, pixels, rggb),
            warp_of(Transform::translation(DVec2::new(k as f64, 0.0))),
        )
    };
    let config = DrizzleConfig {
        fill_value: -1.0,
        ..kernel_config(Kernel::Square, 2.0, 0.8)
    };
    let drizzle = |frames: Vec<DrizzleFrame<CfaImage>>, normalization| {
        DrizzleConfig {
            stack: StackConfig {
                normalization,
                weighting: Weighting::Equal,
                ..StackConfig::light()
            },
            ..config.clone()
        }
        .drizzle_cfa_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap()
    };
    let all = drizzle(
        (0..affine.len()).map(frame).collect(),
        Normalization::Global,
    );
    let alone = drizzle(vec![frame(0)], Normalization::None);
    let bound = 16.0 * f32::EPSILON * 4.0;
    let mut compared = 0;
    for c in [0, 2] {
        for (idx, (&value, &expected)) in all
            .image
            .channel(c)
            .pixels()
            .iter()
            .zip(alone.image.channel(c).pixels())
            .enumerate()
        {
            if value == -1.0 || expected == -1.0 {
                continue;
            }
            compared += 1;
            assert!(
                (value - expected).abs() <= bound,
                "channel {c} pixel {idx}: {value} against {expected}"
            );
        }
    }
    assert!(compared > 0, "no red or blue pixel was compared");
}

/// A frame of another mosaic pattern is refused before it deposits anything: its photosites
/// would reach other channels at the same positions.
#[test]
fn a_cfa_drizzle_refuses_a_frame_of_another_pattern() {
    let size = USize2::new(6, 6);
    let frame = |pattern| {
        DrizzleFrame::new(
            make_cfa(
                size,
                vec![0.5; size.pixel_count()],
                CfaType::Mosaic(Mosaic::Bayer(pattern)),
            ),
            warp_of(Transform::identity()),
        )
    };
    let error = DrizzleConfig {
        stack: plain_stack(),
        ..kernel_config(Kernel::Turbo, 1.0, 1.0)
    }
    .drizzle_cfa_images(
        vec![frame(BayerPattern::Rggb), frame(BayerPattern::Bggr)],
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    )
    .unwrap_err();
    assert!(
        matches!(
            error,
            DrizzleError::Stack(StackError::Admission(AdmissionError::CfaPatternMismatch {
                idx: 1,
                expected: Some(CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb))),
                actual: Some(CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr))),
                reference_idx: 0,
            }))
        ),
        "{error:?}"
    );
}

/// The green proxy registers a dithered pair to the transform the demosaiced pair registers to,
/// and both to the truth: an RGGB rendering of one star field, the second frame shifted by
/// (3.37, −2.61), red and blue photosites at 0.6 and 0.8 of the green's response.
///
/// The bound is the registration's own error: a translation fitted to `n` pairs is their mean
/// offset, off by `σ√2/√n` per axis for centroid error `σ` per axis, measured against the
/// render's truth on the proxies' detections; five of those, √2 for the distance. The two fits
/// differ by no more than both errors together.
#[test]
fn the_green_proxy_registers_a_pair_as_the_demosaiced_pair_does() {
    let size = USize2::new(256, 256);
    let seed = 7;
    let truth = Transform::translation(DVec2::new(3.37, -2.61));
    let scene = Scene::scatter(
        size,
        Scatter {
            count: 60,
            flux: (6.0, 16.0),
            placement: Placement::Uniform { margin: 16.0 },
            seed,
        },
        BgField::Uniform { level: 0.1 },
    );
    let camera = Camera::realistic(4.0);
    let reference = render(&scene, &camera, &Observation::reference(seed));
    let target = render(
        &scene,
        &camera,
        &Observation {
            transform: truth,
            ..Observation::reference(seed + 1)
        },
    );
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let mosaic = |frame: &SimFrame| -> CfaImage {
        let gains = [0.6, 1.0, 0.8];
        let pixels = frame
            .image
            .channel(0)
            .iter()
            .enumerate()
            .map(|(idx, &value)| {
                let pos = USizeVec2::new(idx % size.width, idx / size.width);
                value * gains[rggb.slot_at(pos)]
            })
            .collect();
        make_cfa(size, pixels, rggb)
    };

    let mut config = StarDetectionConfig::default();
    config.fwhm.mode = None;
    config.filter.min_snr = 5.0;
    config.extraction.sigma_threshold = 3.0;
    let mut detector = StarDetector::new(config);
    let registrar = Registrar::new(RegistrationConfig {
        model: TransformModel::Plain(ModelChoice::Fixed(TransformType::Translation)),
        ..Default::default()
    });
    let mut register_on = |reference: LinearImage, target: LinearImage| {
        let stars = [
            detector.detect(&reference).stars,
            detector.detect(&target).stars,
        ];
        let result = registrar.register(&stars[0], &stars[1]).unwrap();
        (
            result.warp().linear().apply(DVec2::ZERO),
            result.matches().len(),
            stars,
        )
    };
    let (proxy, inliers, proxy_stars) = register_on(
        mosaic(&reference).green_proxy(),
        mosaic(&target).green_proxy(),
    );
    let demosaic = |frame: &SimFrame| mosaic(frame).demosaic_measured(MarkesteijnPasses::One);
    let (demosaiced, _, _) = register_on(demosaic(&reference), demosaic(&target));

    let sigma =
        metrics::centroid_sigma(&[(&reference, &proxy_stars[0]), (&target, &proxy_stars[1])]);
    let bound = 5.0 * sigma * 2f64.sqrt() / (inliers as f64).sqrt() * 2f64.sqrt();
    let shift = truth.apply(DVec2::ZERO);
    assert!(
        proxy.distance(shift) <= bound,
        "the proxy registers {proxy}, the truth {shift}, bound {bound}"
    );
    assert!(
        demosaiced.distance(shift) <= bound,
        "the demosaiced frames register {demosaiced}, the truth {shift}, bound {bound}"
    );
    assert!(
        proxy.distance(demosaiced) <= 2.0 * bound,
        "the proxy registers {proxy}, the demosaiced frames {demosaiced}"
    );
}
