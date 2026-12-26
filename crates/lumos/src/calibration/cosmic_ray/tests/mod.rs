#![expect(
    clippy::cast_sign_loss,
    reason = "test fixtures are small images, with non-negative coordinates and offsets of a few dozen pixels"
)]

mod reference;
mod scratch;

use std::array;

use common::{Buffer2, Libm};
use glam::{USizeVec2, Vec2};

use crate::bg_mesh::color_mesh::ColorMesh;
use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;
use crate::calibration::cosmic_ray::cosmic_ray_config::NoiseEstimation;
use crate::calibration::cosmic_ray::kept_out::KeptOut;
use crate::calibration::cosmic_ray::mosaic_view::MosaicView;
use crate::calibration::cosmic_ray::noise_model::{NoiseModel, PixelBgs};
use crate::calibration::cosmic_ray::pixel_repair::{PixelRepair, Replacement};
use crate::calibration::cosmic_ray::window_median::{LANES, WindowMedian};
use crate::calibration::cosmic_ray::*;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::masked_plane::MaskedPlane;
use crate::internals::assertions::bits;
use crate::internals::cfa::{XTRANS_PATTERN, cfa_from_plane};
use crate::internals::synthetic::sky_field::{GaussianStars, Sky, SkyField, SyntheticSkyNoise};
use crate::math::statistics;
use crate::math::statistics::median_mad::MedianMad;
use crate::noise::QUANTIZATION_SIGMA_PER_STEP;
use common::Rng;

/// `image` cleaned by a detector of its own: what one frame of a run's first light meets.
fn reject(image: &mut CfaImage, config: &CosmicRayConfig) -> Result<usize, CosmicRayError> {
    CosmicRayDetector::new().reject(image, config)
}

/// 64×64: flat sky + deterministic Gaussian noise (σ≈0.003) + three well-sampled stars (FWHM≈3 px).
/// Unclamped, because the tests inject cosmic rays above the ceiling afterwards.
fn synthetic_field() -> SkyField {
    let sky = Sky {
        level: 0.05,
        noise: Some(SyntheticSkyNoise {
            sigma: 0.003,
            seed: 7,
        }),
        clamp: false,
    };
    let stars = [
        (Vec2::new(20.0, 20.0), 0.6),
        (Vec2::new(44.0, 30.0), 0.45),
        (Vec2::new(32.0, 50.0), 0.7),
    ];
    SkyField::render(
        USize2::new(64, 64),
        sky,
        GaussianStars {
            sigma: 1.3,
            peaks: &stars,
        },
    )
}

#[test]
fn removes_cosmic_rays_preserves_stars() {
    let SkyField {
        pixels: mut data,
        centers: star_cores,
    } = synthetic_field();
    let size = data.size();
    let crs = [
        USizeVec2::new(10, 10),
        USizeVec2::new(54, 12),
        USizeVec2::new(12, 54),
        USizeVec2::new(50, 50),
    ];
    let streak = [
        USizeVec2::new(30, 8),
        USizeVec2::new(31, 8),
        USizeVec2::new(32, 8),
    ];
    for &p in crs.iter().chain(&streak) {
        data[size.idx_of(p)] = 0.95;
    }
    let star_vals: Vec<f32> = star_cores.iter().map(|&p| data[size.idx_of(p)]).collect();

    let mut img = cfa_from_plane(data, CfaType::Mono);
    let count = reject(&mut img, &CosmicRayConfig::default()).unwrap();
    let hits: Vec<USizeVec2> = crs.iter().chain(&streak).copied().collect();
    assert_only_grown(&img, &hits, 1, count);
    let out = img.data().pixels();

    for &p in &hits {
        assert!(
            out[size.idx_of(p)] < 0.2,
            "CR at ({},{}) not removed: {}",
            p.x,
            p.y,
            out[size.idx_of(p)]
        );
    }
    for (&p, &orig) in star_cores.iter().zip(&star_vals) {
        assert!(
            (out[size.idx_of(p)] - orig).abs() < 1e-6,
            "star core at ({},{}) was altered: {} vs {orig}",
            p.x,
            p.y,
            out[size.idx_of(p)]
        );
    }
}

/// The `count` pixels taken of `image` are the `hits`, and those the growth took beside one: `reach`
/// px off it at most, the next pixel of its color. The growth tests no contrast, as astroscrappy's,
/// so it is the noise there that says which it takes.
fn assert_only_grown(image: &CfaImage, hits: &[USizeVec2], reach: usize, count: usize) {
    let flags = image.flags().unwrap();
    let taken: Vec<USizeVec2> = (0..image.size().pixel_count())
        .map(|idx| image.size().point_of(idx))
        .filter(|&at| flags.at_pos(at) != QualityFlags::default())
        .collect();
    assert_eq!(taken.len(), count);
    for &at in &taken {
        let repaired = QualityFlags::COSMIC_RAY.union(QualityFlags::REPAIRED);
        assert_eq!(flags.at_pos(at), repaired, "{at}");
        let off = |hit: &USizeVec2| {
            let (dx, dy) = (hit.x.abs_diff(at.x), hit.y.abs_diff(at.y));
            dx.max(dy) <= reach && dx % reach == 0 && dy % reach == 0
        };
        assert!(hits.iter().any(off), "{at} is beside no hit");
    }
    for hit in hits {
        assert!(taken.contains(hit), "{hit} was left");
    }
}

#[test]
fn clean_field_few_false_positives() {
    let field = synthetic_field();
    let count = reject(
        &mut cfa_from_plane(field.pixels, CfaType::Mono),
        &CosmicRayConfig::default(),
    )
    .unwrap();
    assert_eq!(count, 0, "a clean field flags nothing");
}

/// A spike of A = 0.045 on noise of N = 0.003 has S = 2A / 2N = 15: a `detection_sigma` of 3 flags
/// it, and at 60 not one pixel is flagged.
#[test]
fn detection_sigma_is_the_contrast_a_spike_is_flagged_at() {
    let SkyField {
        pixels: mut data, ..
    } = synthetic_field();
    let spike = USizeVec2::new(40, 40);
    let idx = data.size().idx_of(spike);
    data[idx] = 0.05 + 0.045;
    let rejected = |detection_sigma| {
        let mut image = cfa_from_plane(data.clone(), CfaType::Mono);
        let config = CosmicRayConfig {
            detection_sigma,
            ..Default::default()
        };
        let count = reject(&mut image, &config).unwrap();
        (image, count)
    };
    let (sensitive, _) = rejected(3.0);
    let flags = sensitive.flags().unwrap();
    assert!(flags.at_pos(spike).intersects(QualityFlags::COSMIC_RAY));
    let (strict, count) = rejected(60.0);
    assert_eq!(count, 0);
    assert!(
        strict
            .flags()
            .is_none_or(|flags| !flags.contains(QualityFlags::COSMIC_RAY))
    );
}

#[test]
fn measured_and_stated_gains_both_catch_a_bright_cr() {
    // Both noise models must flag an obvious bright CR among the stars, and nothing off it.
    let SkyField {
        pixels: mut data, ..
    } = synthetic_field();
    let size = data.size();
    let cr = USizeVec2::new(15, 33);
    data[size.idx_of(cr)] = 0.99;
    for noise in [
        NoiseEstimation::Measured,
        NoiseEstimation::Gain {
            electrons_per_adu: 1.5,
        },
    ] {
        let mut img = cfa_from_plane(data.clone(), CfaType::Mono);
        img.metadata
            .derived
            .set_quantization_sigma(Some(QUANTIZATION_SIGMA_PER_STEP / 4095.0));
        let count = reject(
            &mut img,
            &CosmicRayConfig {
                noise,
                ..Default::default()
            },
        )
        .unwrap();
        assert_only_grown(&img, &[cr], 1, count);
    }
}

#[test]
fn bayer_removes_cosmic_rays_preserves_star() {
    // Bayer deinterleave path: a well-sampled star + CRs across all four 2×2 phases. The CRs go;
    // the star core survives.
    let size = USize2::new(48, 48);
    let sky = Sky {
        level: 0.05,
        noise: Some(SyntheticSkyNoise {
            sigma: 0.003,
            seed: 11,
        }),
        clamp: false,
    };
    let SkyField {
        pixels: mut data, ..
    } = SkyField::render(
        size,
        sky,
        GaussianStars {
            sigma: 2.5,
            peaks: &[(Vec2::new(24.0, 24.0), 0.6)],
        },
    );
    let core = USizeVec2::new(24, 24);
    let star = data[size.idx_of(core)];
    let crs = [
        USizeVec2::new(8, 8),
        USizeVec2::new(9, 12),
        USizeVec2::new(12, 41),
        USizeVec2::new(37, 37),
    ];
    for &p in &crs {
        data[size.idx_of(p)] = 0.95;
    }
    let mut img = cfa_from_plane(data, CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)));
    let count = reject(&mut img, &CosmicRayConfig::default()).unwrap();
    let out = img.data().pixels();
    for &p in &crs {
        assert!(
            out[size.idx_of(p)] < 0.2,
            "Bayer CR ({},{}) not removed: {}",
            p.x,
            p.y,
            out[size.idx_of(p)]
        );
    }
    assert!(
        out[size.idx_of(core)] > 0.5,
        "star core gutted: {} (was {star})",
        out[size.idx_of(core)]
    );
    // The noise is the local sky σ of each color, which the star does not inflate. A photosite's
    // neighbours in its color lie 2 px off.
    assert_only_grown(&img, &crs, 2, count);
}

/// A field of 1681 stars, or of as many hits, 24 px apart on a sky of 0.05 with noise of 0.003, for
/// the shares a pass takes: `light` gives each object's place, of a random phase, and its peak, 20σ
/// to 280σ, to add it to the plane.
fn object_field(seed: u64, mut light: impl FnMut(&mut Buffer2<f32>, Vec2, f32)) -> Buffer2<f32> {
    let mut rng = Rng::seeded(seed);
    let mut plane = Buffer2::new_filled((1024, 1024), 0.0f32);
    for grid_y in 1..42u8 {
        for grid_x in 1..42u8 {
            let place = Vec2::new(
                f32::from(grid_x).mul_add(24.0, 2.0 * rng.unit_f32()),
                f32::from(grid_y).mul_add(24.0, 2.0 * rng.unit_f32()),
            );
            let peak = 0.06 * (0.85f32 / 0.06).libm_powf(rng.unit_f32());
            light(&mut plane, place, peak);
        }
    }
    for value in &mut plane {
        // The photons of the light above the sky, the sky's own being the noise's.
        let sigma = 0.003 * (1.0 + *value / 0.05).sqrt();
        *value += sigma.mul_add(rng.standard_normal() as f32, 0.05);
    }
    plane
}

/// A star as sharp as a hit in its own color keeps its core: of stars of FWHM 2.5 px on a Bayer
/// mosaic under one in 200 lose a pixel of their middle 3 × 3, where the Laplacian and its contrast
/// alone take every one, `median₃` erasing a core of one photosite a color. It is told by the light
/// beside it, in the other colors. Red stars, with a half and a quarter of their light in green and
/// blue, lose under one in ten.
#[test]
fn a_sharp_star_on_a_mosaic_keeps_its_core() {
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let sigma = 2.5 / 2.3548f32;
    for (response, most) in [([1.0f32; 3], 8), ([1.0, 0.5, 0.25], 168)] {
        let mut cores = Vec::new();
        let plane = object_field(253, |plane, place, peak| {
            let middle = USizeVec2::new(place.x.round() as usize, place.y.round() as usize);
            cores.push(middle);
            for y in middle.y - 8..=middle.y + 8 {
                for x in middle.x - 8..=middle.x + 8 {
                    let color = cfa_type.slot_at(USizeVec2::new(x, y));
                    let distance = Vec2::new(x as f32, y as f32).distance_squared(place);
                    plane[(x, y)] +=
                        response[color] * peak * (-distance / (2.0 * sigma * sigma)).libm_exp();
                }
            }
        });
        let mut image = cfa_from_plane(plane, cfa_type);
        reject(&mut image, &CosmicRayConfig::default()).unwrap();
        let flags = image.flags().unwrap();
        let lost = cores
            .iter()
            .filter(|core| {
                (core.y - 1..=core.y + 1).any(|y| {
                    (core.x - 1..=core.x + 1).any(|x| {
                        flags
                            .at_pos(USizeVec2::new(x, y))
                            .intersects(QualityFlags::COSMIC_RAY)
                    })
                })
            })
            .count();
        assert_eq!(cores.len(), 1681);
        assert!(lost <= most, "{response:?}: {lost}");
    }
}

/// A hit of 3 × 3 or 4 × 4 equal pixels has light on every side of its middle, as a star has. Its
/// border shows as a hit first, and once that is repaired the middle does: under one pixel in a
/// thousand is missed, the faintest hits of 20σ, on a mono plane and on a mosaic.
#[test]
fn a_square_hit_is_found_whole() {
    for cfa_type in [
        CfaType::Mono,
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    ] {
        for side in [3, 4] {
            let mut struck = Vec::new();
            let plane = object_field(77, |plane, place, peak| {
                for y in place.y as usize..place.y as usize + side {
                    for x in place.x as usize..place.x as usize + side {
                        plane[(x, y)] += peak;
                        struck.push(USizeVec2::new(x, y));
                    }
                }
            });
            let mut image = cfa_from_plane(plane, cfa_type);
            reject(&mut image, &CosmicRayConfig::default()).unwrap();
            let flags = image.flags().unwrap();
            let missed = struck
                .iter()
                .filter(|&&at| !flags.at_pos(at).intersects(QualityFlags::COSMIC_RAY))
                .count();
            assert!(
                1000 * missed <= struck.len(),
                "{cfa_type:?}, {side} a side: {missed} of {}",
                struck.len()
            );
        }
    }
}

/// A repair takes the median of the unflagged pixels of the 5 × 5 around it and none another repair
/// writes, so their order tells nothing: a lone pixel, one in the corner, a 2 × 2 block whose pixels
/// lie in each other's windows, and a block of 5 × 5 whose middle has no pixel of its own window
/// left. For that one, (9, 2), the window widens to the first ring with an unmasked pixel, reach 3:
/// rows y −1 to 5 (−1 clamped to 0) and columns x 6 to 12 (12 clamped to 11). Its unmasked pixels are
/// x = 6 of the top row (6) and of rows 0 to 4 (6, 18, 30, 42, 54), and the bottom row y = 5 (66 to
/// 71, then 71 again for x = 12): 13 values, 6, 6, 18, 30, 42, 54, 66, 67, 68, 69, 70, 71, 71, whose
/// median, the 7th, is 66. With every pixel flagged each takes the sky.
#[test]
fn a_repair_reads_only_measured_neighbours() {
    let size = USize2::new(12, 12);
    let pixels = Buffer2::from_fn(size, |at| (at.y * 12 + at.x) as f32);
    let sky = Buffer2::new_filled(size, 0.5f32);
    let mesh = ColorMesh::measure(MaskedPlane::from(&sky), &CfaType::Mono, BG_TILE_SIZE, 0.0);
    let mut mask = BitBuffer2::new_default(size);
    for (x, y) in [(6, 6), (0, 0), (2, 9), (3, 9), (2, 10), (3, 10)] {
        mask.set_at(USizeVec2::new(x, y), true);
    }
    for y in 0..5 {
        for x in 7..12 {
            mask.set_at(USizeVec2::new(x, y), true);
        }
    }
    let repair = |flagged: &BitBuffer2| {
        let mut repaired = pixels.clone();
        let replacements = PixelRepair {
            view: MosaicView {
                data: &pixels,
                cfa_type: CfaType::Mono,
                lattice: Lattice { size, step: 1 },
                noise: NoiseModel::Sky { pedestal: 0.0 },
                bgs: PixelBgs {
                    mesh: &mesh,
                    flat_gain: None,
                },
            },
            flagged,
            unread: None,
        }
        .replacements();
        for Replacement { pos, value } in replacements {
            assert_ne!(value, pixels[size.idx_of(pos)], "{pos:?} is unchanged");
            repaired[size.idx_of(pos)] = value;
        }
        repaired
    };
    let got = repair(&mask);
    let expected = reference::repaired(&pixels, 1, |_| false, |at| mask.get_at(at), |_| 0.5);
    assert_eq!(got, expected);
    assert_eq!(got[(9, 2)], 66.0);

    let mut everything = BitBuffer2::new_default(size);
    everything.fill(true);
    assert_eq!(repair(&everything), sky);
}

/// The detector finds and leaves what [`reference::clean`] does, bit for bit, which takes every
/// figure at every pixel of every pass: on a mono plane and on a mosaic, over more rows than a band
/// and a width no block divides, with a sharp star, a wide one, one saturated and a pixel of no
/// measurement, and hits of one pixel to sixteen, on the corner, along an edge, across two bands and
/// beside a star. The second pass finds more, the middles of the larger hits, and none is left for
/// the last.
#[test]
fn the_detector_finds_what_the_whole_planes_do() {
    let size = USize2::new(101, 90);
    let stars = [
        (Vec2::new(20.0, 70.3), 1.0, 0.8),
        (Vec2::new(60.4, 31.0), 1.9, 0.5),
        (Vec2::new(80.0, 66.0), 1.6, 9.0),
    ];
    let hits: [((usize, usize), usize); 9] = [
        ((0, 0), 1),
        ((10, 10), 1),
        ((40, 50), 3),
        ((75, 16), 4),
        ((30, 30), 4),
        ((99, 40), 2),
        ((85, 12), 2),
        ((63, 33), 1),
        ((50, 89), 1),
    ];
    for cfa_type in [
        CfaType::Mono,
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    ] {
        let mut rng = Rng::seeded(23);
        let mut plane = Buffer2::from_fn(size, |at| {
            let light: f32 = stars
                .iter()
                .map(|&(centre, sigma, peak): &(Vec2, f32, f32)| {
                    let distance = Vec2::new(at.x as f32, at.y as f32).distance_squared(centre);
                    peak * (-distance / (2.0 * sigma * sigma)).libm_exp()
                })
                .sum();
            let sky = 0.1 + 0.05 * cfa_type.slot_at(at) as f32;
            (sky + light + 0.01 * rng.standard_normal() as f32).min(1.0)
        });
        for ((x, y), side) in hits {
            for at_y in y..y + side {
                for at_x in x..x + side {
                    plane[(at_x, at_y)] = 0.9;
                }
            }
        }
        plane[(50, 60)] = 0.0;
        let flags = PixelFlags::from_fn(size, |idx| match plane[idx] {
            0.0 => QualityFlags::NO_DATA,
            1.0 => QualityFlags::SATURATED,
            _ => QualityFlags::default(),
        });
        let mut image = cfa_from_plane(plane, cfa_type);
        image.set_flags(flags);

        let mut before = 0;
        for max_iterations in [1, 2, 4] {
            let config = CosmicRayConfig {
                max_iterations,
                ..Default::default()
            };
            let expected = reference::clean(&image, &config);
            let mut cleaned = image.clone();
            let count = reject(&mut cleaned, &config).unwrap();
            let cosmic = |idx: usize| {
                let flags = cleaned.flags().unwrap();
                flags.at(idx).intersects(QualityFlags::COSMIC_RAY)
            };
            let differ: Vec<USizeVec2> = (0..size.pixel_count())
                .filter(|&idx| cosmic(idx) != expected.found[idx])
                .map(|idx| size.point_of(idx))
                .collect();
            assert!(
                differ.is_empty(),
                "{cfa_type:?}, {max_iterations}: {differ:?}"
            );
            assert_eq!(bits(cleaned.data().pixels()), bits(expected.data.pixels()));
            assert!(
                count > before || max_iterations == 4,
                "{cfa_type:?}, {max_iterations}"
            );
            before = count;
        }
    }
}

/// Each field at the edge of what the detector can run with: the default passes, and every row
/// breaks exactly one field and is rejected on it.
#[test]
fn validate_rejects_each_field_out_of_range() {
    assert_eq!(CosmicRayConfig::default().validate(), Ok(()));
    let gain = |electrons_per_adu| NoiseEstimation::Gain { electrons_per_adu };
    for (field, config) in [
        (
            "cosmic-ray detection_sigma",
            CosmicRayConfig {
                detection_sigma: 0.0,
                ..Default::default()
            },
        ),
        (
            "cosmic-ray detection_sigma",
            CosmicRayConfig {
                detection_sigma: f32::NAN,
                ..Default::default()
            },
        ),
        (
            "cosmic-ray contrast_limit",
            CosmicRayConfig {
                contrast_limit: -1.0,
                ..Default::default()
            },
        ),
        (
            "cosmic-ray growth_fraction",
            CosmicRayConfig {
                growth_fraction: 0.0,
                ..Default::default()
            },
        ),
        (
            "cosmic-ray growth_fraction",
            CosmicRayConfig {
                growth_fraction: 1.5,
                ..Default::default()
            },
        ),
        (
            "cosmic-ray max_iterations",
            CosmicRayConfig {
                max_iterations: 0,
                ..Default::default()
            },
        ),
        (
            "cosmic-ray electrons_per_adu",
            CosmicRayConfig {
                noise: gain(0.0),
                ..Default::default()
            },
        ),
        (
            "cosmic-ray electrons_per_adu",
            CosmicRayConfig {
                noise: gain(f32::INFINITY),
                ..Default::default()
            },
        ),
    ] {
        let error = config.validate().unwrap_err();
        assert_eq!(error.field, field, "{config:?}");
    }
    let edge = CosmicRayConfig {
        growth_fraction: 1.0,
        max_iterations: 1,
        noise: gain(1.5),
        ..Default::default()
    };
    assert_eq!(edge.validate(), Ok(()));
}

#[test]
fn a_stated_gain_needs_a_unit_on_the_frame() {
    let mut image = cfa_from_plane(synthetic_field().pixels, CfaType::Mono);
    let config = CosmicRayConfig {
        noise: NoiseEstimation::Gain {
            electrons_per_adu: 1.5,
        },
        ..Default::default()
    };
    assert_eq!(
        reject(&mut image, &config),
        Err(CosmicRayError::UnknownAdcStep)
    );
}

/// A faint hit on a steep sky gradient is caught: the noise is each pixel's local σ about the
/// mesh's tile planes, which the gradient does not inflate. A 128 × 128 mono frame with the sky
/// rising from 0.05 to 0.45 across it and white noise of σ 0.002; a hit of +0.04, 20σ, at
/// (70, 70). The whole frame's MAD reads the gradient, about 0.1 in σ, and against that the hit
/// is under half a σ: a whole-frame noise model would never flag it.
#[test]
fn a_faint_hit_on_a_gradient_is_caught() {
    let size = USize2::new(128, 128);
    let mut rng = Rng::seeded(0x6A);
    let mut pixels = Buffer2::from_fn((128, 128), |at| {
        0.05 + 0.4 * at.x as f32 / 128.0 + 0.002 * rng.standard_normal() as f32
    });
    let hit = USizeVec2::new(70, 70);
    pixels[size.idx_of(hit)] += 0.04;
    let whole_frame_sigma = MedianMad::of_mut(&mut pixels.clone()).sigma();
    assert!(whole_frame_sigma > 0.08, "premise: {whole_frame_sigma}");
    let mut image = cfa_from_plane(pixels, CfaType::Mono);
    reject(&mut image, &CosmicRayConfig::default()).unwrap();
    assert!(
        image
            .flags()
            .unwrap()
            .at_pos(hit)
            .intersects(QualityFlags::COSMIC_RAY),
        "the hit was missed"
    );
}

/// Every window median is the value `median_mut` picks from the pixel's replicated window, to the
/// bit: at each radius the detector uses, on frames narrower than one group of eight and wider,
/// with the values `total_cmp` orders apart from the rest (NaN of both signs, both infinities,
/// both zeros and subnormals) among random ones.
#[test]
fn window_medians_match_the_sorted_window_to_the_bit() {
    let mut rng = Rng::seeded(31);
    let special = [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        1e-40,
        -1e-40,
    ];
    for (width, height) in [(5, 4), (13, 7), (21, 13), (40, 9)] {
        let size = USize2::new(width, height);
        let data: Vec<f32> = (0..size.pixel_count())
            .map(|_| {
                let pick = rng.unit_f32();
                if pick < 0.1 {
                    special[(rng.unit_f32() * special.len() as f32) as usize % special.len()]
                } else if pick < 0.2 {
                    0.5
                } else {
                    rng.unit_f32() - 0.5
                }
            })
            .collect();
        for r in [1, 2, 3] {
            let plane = Buffer2::new((width, height), data.clone());
            let median = WindowMedian {
                data: &plane,
                lattice: Lattice { size, step: 1 },
                radius: r as isize,
            };
            let mut lanes = Vec::new();
            let medians: Vec<f32> = (0..size.pixel_count())
                .map(|idx| {
                    // The pixel in a lane of its own, the others elsewhere in its row.
                    let at = size.point_of(idx);
                    let lane = idx % LANES;
                    let cols =
                        array::from_fn(|other| (at.x + other + LANES * width - lane) % width);
                    median.at(at.y, &cols, &mut lanes)[lane]
                })
                .collect();
            for y in 0..height {
                for x in 0..width {
                    let mut window = Vec::new();
                    for dy in 0..=2 * r {
                        let yy = (y + dy).saturating_sub(r).min(height - 1);
                        for dx in 0..=2 * r {
                            let xx = (x + dx).saturating_sub(r).min(width - 1);
                            window.push(data[yy * width + xx]);
                        }
                    }
                    let expected = statistics::median_mut(&mut window);
                    assert_eq!(
                        medians[y * width + x].to_bits(),
                        expected.to_bits(),
                        "{width}x{height}, r {r}, at ({x}, {y})"
                    );
                }
            }
        }
    }
}

/// A saturated star that bleeds down its column has light on two sides of the bleed alone, and
/// steep edges, L.A.Cosmic's classic false positive: astroscrappy masks a saturated pixel whose 5×5
/// median passes a tenth of the saturation level, grown 4 pixels, and so does this pass. A star of
/// σ 1.6 and peak 40 clipped at 0.9 has a core of 69 pixels to a radius of about 4.4, and its bleed 7
/// pixels either way adds 6. The same frame without its saturation flags has 6 of them marked cosmic
/// rays; with them none is, while a hit that saturates a single pixel 14 pixels off, its 5×5 median
/// the sky, is still found and repaired from the sky around it, and its flag of a bound goes with
/// the value it bounded. 200 sky pixels that a repair took from a clip count as no clip: read as
/// one, they would bring the clip level down to the sky and keep the hit out as a star's core.
#[test]
fn a_clipped_star_and_its_bleed_are_kept_and_a_saturated_hit_is_not() {
    let sky = Sky {
        level: 0.05,
        noise: Some(SyntheticSkyNoise {
            sigma: 0.003,
            seed: 11,
        }),
        clamp: false,
    };
    let size = USize2::new(64, 64);
    let mut data = SkyField::render(
        size,
        sky,
        GaussianStars {
            sigma: 1.6,
            peaks: &[(Vec2::new(30.0, 30.0), 40.0)],
        },
    )
    .pixels;
    let hit = USizeVec2::new(44, 30);
    data[size.idx_of(hit)] = 2.0;
    for y in 23..=37 {
        data[size.idx_of(USizeVec2::new(30, y))] = 2.0;
    }
    for value in data.pixels_mut() {
        *value = value.min(0.9);
    }
    let clipped: Vec<usize> = (0..size.pixel_count())
        .filter(|&idx| data.pixels()[idx] >= 0.9)
        .collect();
    let core: Vec<usize> = clipped
        .iter()
        .copied()
        .filter(|&idx| idx != size.idx_of(hit))
        .collect();
    assert_eq!(core.len(), 75);
    let defects: Vec<usize> = (0..200).collect();
    let rejected = |data: Buffer2<f32>, flag: bool| {
        let mut image = cfa_from_plane(data, CfaType::Mono);
        if flag {
            image.add_flags_at(QualityFlags::SATURATED, &clipped);
            let stars = KeptOut::of(image.data(), image.flags()).unwrap();
            image.add_flags_at(QualityFlags::SATURATED, &defects);
            image.mark_repaired(QualityFlags::DEFECT, &defects);
            let kept_out = KeptOut::of(image.data(), image.flags()).unwrap();
            assert_eq!(kept_out.never_flagged, stars.never_flagged);
        }
        reject(&mut image, &CosmicRayConfig::default()).unwrap();
        image
    };
    let cosmic = |image: &CfaImage, idx: usize| {
        image
            .flags()
            .is_some_and(|flags| flags.at(idx).intersects(QualityFlags::COSMIC_RAY))
    };

    let unflagged = rejected(data.clone(), false);
    assert_eq!(
        core.iter().filter(|&&idx| cosmic(&unflagged, idx)).count(),
        6,
        "without its flags the bleed is taken for a hit, or the test tells nothing"
    );

    let kept = rejected(data, true);
    for &idx in &core {
        assert!(!cosmic(&kept, idx), "core pixel {:?}", size.point_of(idx));
        assert_eq!(kept.data()[idx], 0.9);
    }
    assert_eq!(
        kept.flags().unwrap().at(size.idx_of(hit)),
        QualityFlags::COSMIC_RAY.union(QualityFlags::REPAIRED)
    );
    assert!(
        (kept.data()[size.idx_of(hit)] - 0.05).abs() < 0.02,
        "the hit is repaired from the sky: {}",
        kept.data()[size.idx_of(hit)]
    );
}

/// An X-Trans mosaic is refused and left exactly as it was, samples and flags, before any work:
/// even a gain the frame cannot convert reports the sensor, the first thing the pass checks. Its
/// memory charge is refused the same way.
#[test]
fn an_xtrans_mosaic_is_refused_untouched() {
    let cfa = CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN));
    let size = USize2::new(36, 36);
    let mut data: Vec<f32> = (0..size.pixel_count())
        .map(|idx| 0.04 + 0.01 * cfa.slot_at(size.point_of(idx)) as f32)
        .collect();
    data[size.idx_of(USizeVec2::new(18, 18))] = 0.95;
    let mut image = cfa_from_plane(Buffer2::new(size, data.clone()), cfa);
    image.set_flags(PixelFlags::from_fn(size, |idx| {
        if idx == 7 {
            QualityFlags::SATURATED
        } else {
            QualityFlags::default()
        }
    }));
    let flags = image.flags().unwrap().bytes().to_vec();
    for noise in [
        NoiseEstimation::Measured,
        NoiseEstimation::Gain {
            electrons_per_adu: 1.5,
        },
    ] {
        let config = CosmicRayConfig {
            noise,
            ..Default::default()
        };
        assert_eq!(
            reject(&mut image, &config),
            Err(CosmicRayError::XTransUnsupported)
        );
        assert_eq!(bits(image.data().pixels()), bits(&data));
        assert_eq!(image.flags().unwrap().bytes(), flags);
    }
    assert_eq!(
        heap_bytes(&cfa, size, 1),
        Err(CosmicRayError::XTransUnsupported)
    );
}

/// A detector kept from frame to frame cleans each as a fresh one does, bit for bit, whatever came
/// before it: a mono plane, then a Bayer mosaic of another size, then the mono plane again.
#[test]
fn a_kept_detector_cleans_each_frame_as_a_fresh_one_does() {
    let frame = |size: USize2, cfa_type: CfaType| {
        let mut data = Buffer2::new_filled(size, 0.05f32);
        data[size.idx_of(USizeVec2::new(size.width / 2, size.height / 2))] = 0.95;
        data[size.idx_of(USizeVec2::new(7, 9))] = 0.8;
        cfa_from_plane(data, cfa_type)
    };
    let frames = [
        frame(USize2::new(64, 64), CfaType::Mono),
        frame(
            USize2::new(48, 40),
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        ),
        frame(USize2::new(64, 64), CfaType::Mono),
    ];
    let config = CosmicRayConfig::default();
    let mut kept = CosmicRayDetector::new();
    for (idx, frame) in frames.iter().enumerate() {
        let mut fresh = frame.clone();
        let fresh_count = reject(&mut fresh, &config).unwrap();
        let mut reused = frame.clone();
        let reused_count = kept.reject(&mut reused, &config).unwrap();
        assert!(
            fresh_count > 0,
            "frame {idx}: the fixture must in-paint something"
        );
        assert_eq!(reused_count, fresh_count, "frame {idx}");
        assert_eq!(
            bits(reused.data().pixels()),
            bits(fresh.data().pixels()),
            "frame {idx}"
        );
        assert_eq!(
            reused.flags().map(PixelFlags::bytes),
            fresh.flags().map(PixelFlags::bytes),
            "frame {idx}"
        );
    }
}

/// Integers under a noise of a quarter of a step, a pixel in 22 a step off: the MAD of a tile is 0,
/// and against a noise of nothing every pixel a step up is a hit. The frame's stated quantization floors it, and none is.
#[test]
fn a_noise_the_steps_hide_makes_no_hits() {
    let mut rng = Rng::seeded(29);
    let steps = Buffer2::from_fn((64, 64), |_| {
        (100.0 + 0.25 * rng.standard_normal() as f32).round()
    });
    let found = |quantization_sigma: Option<f32>| {
        let mut image = cfa_from_plane(steps.clone(), CfaType::Mono);
        image
            .metadata
            .derived
            .set_quantization_sigma(quantization_sigma);
        reject(&mut image, &CosmicRayConfig::default()).unwrap()
    };
    assert!(found(None) > 0);
    assert_eq!(found(Some(QUANTIZATION_SIGMA_PER_STEP)), 0);
}
