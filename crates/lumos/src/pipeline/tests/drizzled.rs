//! A registered run that drizzles its lights after their stack.

use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_sampling::{DrizzleSampling, DrizzleScale, DropShape, Pixfrac};
use crate::drizzle::registered_pass::RegisteredPass;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::internals::images::mono_image;
use crate::internals::synthetic::camera::Camera;
use crate::internals::synthetic::observe::{Observation, render};
use crate::internals::synthetic::scene::{BgField, Placement, Scatter, Scene};
use crate::stack_product::StackProduct;
use crate::stack_product::quality_planes::QualityPlanes;
use common::Rng;

use super::*;

/// Light stacked at each frame's own scale and one weight, so a frame's terms are the same whether
/// the run fits it to the reference or the drizzle's own stack does.
fn config(reference: Reference, drizzle: Option<DrizzleConfig>) -> AlignStackConfig {
    AlignStackConfig {
        reference,
        stack: StackConfig {
            quality: QualityPlanes {
                coverage: true,
                weight: true,
                ..QualityPlanes::IMAGE_ONLY
            },
            ..StackConfig::plain(StackConfig::light().combine)
        },
        drizzle,
        ..AlignStackConfig::default()
    }
}

fn pass() -> RegisteredPass {
    let AlignStackConfig { warp, stack, .. } = config(Reference::Auto, None);
    RegisteredPass { warp, stack }
}

/// Each light of `result` that registered, from `lights`, with the warp it registered by.
fn registered<T: Clone>(result: &AlignStackResult, lights: &[T]) -> Vec<DrizzleFrame<T>> {
    lights
        .iter()
        .zip(result.lights())
        .filter_map(|(light, outcome)| {
            Some(DrizzleFrame::new(
                light.clone(),
                outcome.registration.warp()?,
            ))
        })
        .collect()
}

fn assert_same_drizzle(expected: &StackProduct, actual: &StackProduct, label: &str) {
    assert_eq!(expected.image.desc(), actual.image.desc(), "{label}");
    let size = expected.image.desc().size();
    for channel in 0..expected.image.channel_count() {
        let planes = |product: &StackProduct| {
            [
                bits(product.image.channel(channel).pixels()),
                bits(product.weight.as_ref().unwrap().map.channel(channel)),
                bits(
                    product
                        .coverage
                        .as_ref()
                        .unwrap()
                        .to_plane(channel, size)
                        .pixels(),
                ),
            ]
        };
        assert!(
            planes(expected) == planes(actual),
            "{label}: channel {channel}"
        );
    }
    assert_eq!(expected.report.drizzle, actual.report.drizzle, "{label}");
    assert!(actual.inverse_variance.is_none(), "{label}");
    assert!(actual.dispersion.is_none(), "{label}");
}

/// Mosaic lights of one star field on the camera of a test, written as the files a camera leaves.
#[derive(Debug)]
struct MosaicLights {
    camera: Camera,
    stars: Scene,
}

const RGGB: CfaType = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
const SKY: f32 = 0.05;

impl MosaicLights {
    /// `count` stars of `fwhm` over a frame of `size`.
    fn new(size: USize2, count: usize, fwhm: f32) -> Self {
        let scatter = Scatter {
            count,
            flux: (0.5, 4.0),
            placement: Placement::Uniform { margin: 14.0 },
            seed: 5,
        };
        Self {
            camera: Camera {
                cfa_type: RGGB,
                ..Camera::realistic(fwhm)
            },
            stars: Scene::scatter(size, scatter, BgField::Uniform { level: SKY }),
        }
    }

    /// The samples of an exposure `dither` pixels off, of the stars, or of the sky between them.
    fn exposed(&self, seed: u64, dither: DVec2, stars: bool) -> Vec<f32> {
        let observation = Observation {
            transform: Transform::translation(dither),
            ..Observation::reference(seed)
        };
        let sky = Scene {
            sources: Vec::new(),
            ..self.stars.clone()
        };
        let scene = if stars { &self.stars } else { &sky };
        let light = render(scene, &self.camera, &observation).image;
        light.channel(0).pixels().to_vec()
    }

    fn write(&self, scratch: &TempDir, idx: usize, samples: Vec<f32>) -> PathBuf {
        let path = scratch.join(format!("light_{idx}.fits"));
        cfa::save(&path, &make_cfa(self.stars.size, samples, RGGB)).unwrap();
        path
    }
}

/// Mosaic lights drizzle each photosite into its color's channel, as `drizzle_cfa_images` drizzles
/// them with the run's warps in hand, on either spilled tier around the found reference.
#[test]
fn mosaic_lights_drizzle_by_color_around_the_found_reference() {
    assert_mosaic_lights_drizzle(&Reference::Auto, [Tier::Spill, Tier::Kept]);
}

/// The same, resident and spilled, around a named reference.
#[test]
fn mosaic_lights_drizzle_by_color_around_a_named_reference() {
    assert_mosaic_lights_drizzle(&Reference::Idx(3), [Tier::Ram, Tier::Spill]);
}

/// The second light has no star, registers to nothing, and is in neither product. The stack beside
/// the drizzle is the one a run that drizzles nothing makes, with no plane it was not asked for.
fn assert_mosaic_lights_drizzle(reference: &Reference, tiers: [Tier; 2]) {
    let scratch = TempDir::new("lumos_drizzled_mosaics");
    let lights = MosaicLights::new(USize2::new(160, 160), 40, 3.0);
    let dithers = [(0.0, 0.0), (0.0, 0.0), (1.6, -0.7), (-0.8, 2.3), (0.4, 1.1)];
    let paths: Vec<PathBuf> = dithers
        .iter()
        .enumerate()
        .map(|(idx, &(x, y))| {
            let samples = lights.exposed(idx as u64, DVec2::new(x, y), idx != 1);
            lights.write(&scratch, idx, samples)
        })
        .collect();
    let mosaics: Vec<CfaImage> = paths
        .iter()
        .map(|path| LoadCtx::default().cfa(path).unwrap())
        .collect();
    let masters = CalibrationMasters::default();
    let run = |drizzle, ingest: &IngestConfig| {
        config(reference.clone(), drizzle)
            .calibrate_align_stack_paths(
                CalibratedLights {
                    groups: &[LightGroup {
                        paths: &paths,
                        masters: &masters,
                    }],
                    cosmic_ray: None,
                },
                ingest,
                ProgressMonitor::unattended(),
            )
            .unwrap()
    };
    let drizzle = DrizzleConfig::default();
    let plain = run(None, &IngestConfig::default());
    assert!(plain.drizzled.is_none());
    assert_eq!(plain.dropped().collect::<Vec<_>>(), [1]);
    let expected = drizzle
        .drizzle_cfa_images(
            registered(&plain, &mosaics),
            &pass(),
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap();
    assert_eq!(expected.image.channel_count(), 3);
    for tier in tiers {
        let label = format!("{reference:?} {tier:?}");
        let ingest = tier.ingest(&scratch, &IngestConfig::default());
        let result = run(Some(drizzle), &ingest);
        assert_same_stack(&plain, &result, &label);
        assert!(result.product.dispersion.is_none(), "{label}");
        assert_same_drizzle(&expected, result.drizzled.as_ref().unwrap(), &label);
    }
}

/// Where a run of linear lights takes them from.
#[derive(Debug, Clone, Copy)]
enum Source {
    Held,
    Files,
}

/// Linear lights drizzle as they are, as `drizzle_images` drizzles them with the run's warps in
/// hand: around the found reference here and a named one below, which between them hold every pair
/// of a reference, a tier and a source.
#[test]
fn linear_lights_drizzle_around_the_found_reference() {
    assert_linear_lights_drizzle(
        &Reference::Auto,
        [
            (Tier::Ram, Source::Files),
            (Tier::Spill, Source::Files),
            (Tier::Kept, Source::Held),
        ],
    );
}

#[test]
fn linear_lights_drizzle_around_a_named_reference() {
    assert_linear_lights_drizzle(
        &Reference::Idx(1),
        [
            (Tier::Ram, Source::Held),
            (Tier::Spill, Source::Held),
            (Tier::Kept, Source::Files),
        ],
    );
}

fn assert_linear_lights_drizzle(reference: &Reference, runs: [(Tier, Source); 3]) {
    let scratch = TempDir::new("lumos_drizzled_linear");
    let LinearLights {
        paths, ingest, ctx, ..
    } = LinearLights::write(&scratch);
    let held: Vec<LinearImage> = paths.iter().map(|path| ctx.linear(path).unwrap()).collect();
    let drizzle = DrizzleConfig::default();
    let config = config(reference.clone(), Some(drizzle));
    let monitor = ProgressMonitor::unattended;
    let mut expected = None;
    for (tier, source) in runs {
        let label = format!("{reference:?} {tier:?} {source:?}");
        let ingest = tier.ingest(&scratch, &ingest);
        let result = match source {
            Source::Held => config.align_stack_images(held.clone(), &ingest, monitor()),
            Source::Files => config.align_stack_paths(&paths, &ingest, monitor()),
        }
        .unwrap();
        assert_eq!(result.stacked_count(), paths.len(), "{label}");
        let expected = expected.get_or_insert_with(|| {
            drizzle
                .drizzle_images(
                    registered(&result, &held),
                    &pass(),
                    &IngestConfig::default(),
                    monitor(),
                )
                .unwrap()
        });
        assert_same_drizzle(expected, result.drizzled.as_ref().unwrap(), &label);
    }
}

/// The drizzle rejects by the stack's dispersion alike whether the run keeps that plane or not.
#[test]
fn a_kept_dispersion_leaves_the_drizzle_as_it_is() {
    let scratch = TempDir::new("lumos_drizzled_dispersion");
    let LinearLights { paths, ingest, .. } = LinearLights::write(&scratch);
    let run = |dispersion: bool| {
        let mut config = config(Reference::Idx(1), Some(DrizzleConfig::default()));
        config.stack.quality.dispersion = dispersion;
        config
            .align_stack_paths(&paths, &ingest, ProgressMonitor::unattended())
            .unwrap()
    };
    let (kept, dropped) = (run(true), run(false));
    assert!(kept.product.dispersion.is_some());
    assert!(dropped.product.dispersion.is_none());
    let [kept, dropped] = [kept, dropped].map(|run| run.drizzled.unwrap());
    assert_eq!(kept.report.drizzle, dropped.report.drizzle);
    for channel in 0..3 {
        assert_eq!(
            bits(kept.image.channel(channel).pixels()),
            bits(dropped.image.channel(channel).pixels()),
            "channel {channel}"
        );
    }
}

/// A drizzle's own configuration is refused as the drizzle's, before any light is worked.
#[test]
fn an_invalid_drizzle_is_refused_before_the_lights() {
    let error = config(
        Reference::Auto,
        Some(DrizzleConfig {
            min_weight_fraction: 2.0,
            ..DrizzleConfig::default()
        }),
    )
    .align_stack_paths(
        &[Path::new("does-not-exist.fits")],
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    )
    .unwrap_err();
    assert!(
        matches!(
            &error,
            AlignStackError::Config(AlignStackConfigError::Drizzle(invalid))
                if invalid.field == "min_weight_fraction"
        ),
        "{error:?}"
    );
}

/// Stars that shine in red alone, as a nebula's behind a dual-band filter, come out of the light
/// preset at the flux a sensor of red photosites alone records, within 1 % over 30 dithered
/// mosaics: the stack they are held to, whose red a demosaic spread over the photosites between,
/// takes none. Without normalization, whose scale is that of the one light it sets the others to,
/// known no better than that light's own gain.
#[test]
fn stars_of_one_color_keep_their_flux() {
    let scratch = TempDir::new("lumos_drizzled_red");
    let size = USize2::new(112, 112);
    let lights = MosaicLights::new(size, 20, 2.5);
    let mut rng = Rng::seeded(9);
    let mut dither = || rng.unit_f64() * 4.0 - 2.0;
    let dithers: Vec<DVec2> = (0..30).map(|_| DVec2::new(dither(), dither())).collect();
    let exposures: Vec<Vec<f32>> = dithers
        .iter()
        .enumerate()
        .map(|(idx, &dither)| lights.exposed(idx as u64, dither, true))
        .collect();
    // The other photosites hold a sky of no star, five of them in turn.
    let skies: [Vec<f32>; 5] =
        std::array::from_fn(|idx| lights.exposed(100 + idx as u64, DVec2::ZERO, false));
    let paths: Vec<PathBuf> = exposures
        .iter()
        .enumerate()
        .map(|(idx, stars)| {
            let mut samples = skies[idx % skies.len()].clone();
            for (pos, sample) in samples.iter_mut().enumerate() {
                if RGGB.slot_at(size.point_of(pos)) == 0 {
                    *sample = stars[pos];
                }
            }
            lights.write(&scratch, idx, samples)
        })
        .collect();
    let scale = DrizzleScale::new(1.0);
    let sampling = DrizzleSampling::Drops {
        shape: DropShape::Square,
        scale,
        pixfrac: Pixfrac::new(1.0),
    };
    let drizzle = DrizzleConfig {
        sampling,
        ..DrizzleConfig::default()
    };
    let result = AlignStackConfig {
        drizzle: Some(drizzle),
        reference: Reference::Idx(0),
        stack: StackConfig {
            normalization: Normalization::None,
            ..StackConfig::light()
        },
        ..AlignStackConfig::default()
    }
    .calibrate_align_stack_paths(
        CalibratedLights {
            groups: &[LightGroup {
                paths: &paths,
                masters: &CalibrationMasters::default(),
            }],
            cosmic_ray: None,
        },
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    )
    .unwrap();
    assert_eq!(result.stacked_count(), 30);
    let red: Vec<LinearImage> = exposures
        .into_iter()
        .map(|samples| mono_image(size, samples))
        .collect();
    let red = drizzle
        .drizzle_images(
            registered(&result, &red),
            &pass(),
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap();
    // The reference's grid is the scene's, moved by the first dither.
    let flux = |product: &StackProduct| -> f64 {
        lights
            .stars
            .sources
            .iter()
            .map(|source| {
                let at = (source.pos + dithers[0]).round().as_usizevec2();
                (at.y - 4..=at.y + 4)
                    .flat_map(|y| (at.x - 4..=at.x + 4).map(move |x| (x, y)))
                    .map(|at| f64::from(product.image.channel(0)[at] - SKY))
                    .sum::<f64>()
            })
            .sum()
    };
    let (drizzled, truth) = (flux(result.drizzled.as_ref().unwrap()), flux(&red));
    assert!(
        (drizzled / truth - 1.0).abs() < 0.01,
        "{drizzled} of {truth}"
    );
}
