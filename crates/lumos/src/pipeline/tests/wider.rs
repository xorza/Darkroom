//! Registered runs onto an anchor, onto another frame than the reference's, over nights with their
//! own masters, and with the worst lights left out.

use crate::calibration::cosmic_ray::cosmic_ray_detector::CosmicRayDetector;
use crate::image::error::FrameDescError;
use crate::memory::budget::Budget;
use crate::memory::run_plan::RunPlan;
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::anchor::Anchor;
use crate::pipeline::drop_reason::{DropReason, FilterMeasure};
use crate::pipeline::frame_filter::FrameFilter;
use crate::pipeline::framing::Framing;
use crate::pipeline::group_masters::GroupMasters;
use crate::pipeline::light_files::LightFiles;
use crate::pipeline::light_source::LightSource;
use crate::pipeline::mosaic_preparation::{MosaicLight, MosaicPreparation};
use crate::stack_product::StackProduct;
use crate::stack_product::quality_planes::QualityPlanes;
use crate::star_detection::star::Star;

use super::*;

/// The `size` pixels of `field` from `(x, y)` on, each `gain` times as bright.
fn window(field: &LinearImage, (x, y): (usize, usize), size: USize2, gain: f32) -> LinearImage {
    let plane = field.channel(0);
    let pixels = (0..size.height)
        .flat_map(|row| &plane.row(y + row)[x..x + size.width])
        .map(|&sample| sample * gain)
        .collect();
    LinearImage::from_interleaved(PlanarDesc::new(size, ChannelLayout::Mono), pixels)
}

fn stack(config: &AlignStackConfig, lights: Vec<LinearImage>) -> AlignStackResult {
    config
        .align_stack_images(
            lights,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap()
}

/// Every light at its own scale and one weight, with its coverage and weight, so a pixel of the
/// stack is of the samples there alone, whatever the frame about it.
fn plain(framing: Framing) -> AlignStackConfig {
    AlignStackConfig {
        reference: Reference::Idx(0),
        framing,
        stack: StackConfig {
            quality: QualityPlanes {
                coverage: true,
                weight: true,
                ..QualityPlanes::IMAGE_ONLY
            },
            ..StackConfig::plain(StackConfig::light().combine)
        },
        ..AlignStackConfig::default()
    }
}

/// Two filters' lights, the second set half as bright and dithered otherwise, stacked onto one
/// anchor of another size than theirs: both masters have its size, and the brightest star lies on
/// both within 0.05 px of its place there. No light is then the reference's frame, and the
/// reference itself was warped onto the anchor's grid.
#[test]
fn masters_on_one_anchor_share_its_grid() {
    let field = star_field(USize2::new(300, 280), 60, 777).image;
    let detection = StarDetectionConfig::default();
    let size = USize2::new(220, 200);
    let anchor = Anchor::of(&window(&field, (40, 30), size, 1.0), &detection).unwrap();
    assert_eq!(anchor.size(), size);
    let brightest = |stars: &[Star]| {
        stars
            .iter()
            .filter(|star| !star.saturated)
            .max_by(|a, b| a.flux.total_cmp(&b.flux))
            .unwrap()
            .pos
    };
    let place = brightest(anchor.stars());
    let light = USize2::new(256, 240);
    let sets = [
        [((20, 20), 1.0), ((25, 17), 1.0), ((18, 26), 1.0)],
        [((30, 22), 0.5), ((22, 30), 0.5), ((33, 12), 0.5)],
    ];
    for lights in sets {
        let lights = lights.map(|(at, gain)| window(&field, at, light, gain));
        let config = AlignStackConfig {
            reference: Reference::Anchor(anchor.clone()),
            ..AlignStackConfig::default()
        };
        let result = stack(&config, lights.to_vec());
        assert_eq!(result.stacked_count(), 3);
        assert_eq!(result.product.image.size(), size);
        for light in result.lights() {
            assert!(
                matches!(light.registration, FrameRegistration::Registered { .. }),
                "{:?}",
                light.registration
            );
        }
        let master = StarDetector::new(detection.clone()).detect(&result.product.image);
        let distance = brightest(&master.stars).distance(place);
        assert!(distance < 0.05, "{distance} px off the anchor's");
    }

    // One light is a run of its own on an anchor.
    let config = AlignStackConfig {
        reference: Reference::Anchor(anchor),
        ..AlignStackConfig::default()
    };
    let alone = stack(&config, vec![window(&field, (20, 20), light, 1.0)]);
    assert_eq!((alone.stacked_count(), alone.reference()), (1, 0));
    assert_eq!(alone.product.image.size(), size);

    let empty = AlignStackConfig {
        reference: Reference::Anchor(Anchor::new(Vec::new(), USize2::new(0, 4))),
        ..AlignStackConfig::default()
    };
    let error = empty
        .align_stack_images(
            vec![window(&field, (0, 0), light, 1.0)],
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            AlignStackError::Config(AlignStackConfigError::AnchorSize(FrameDescError::Desc(_)))
        ),
        "{error:?}"
    );
}

/// The samples `product` holds of `size` pixels from `(x, y)` on, of each plane.
fn region(product: &StackProduct, (x, y): (usize, usize), size: USize2) -> Vec<Vec<u32>> {
    let coverage = product
        .coverage
        .as_ref()
        .unwrap()
        .to_plane(0, product.image.size());
    let weight = product.weight.as_ref().unwrap().map.channel(0);
    let width = product.image.width();
    let of = |pixels: &[f32]| -> Vec<u32> {
        (y..y + size.height)
            .flat_map(|row| &pixels[row * width + x..][..size.width])
            .map(|sample| sample.to_bits())
            .collect()
    };
    vec![
        of(product.image.channel(0).pixels()),
        of(coverage.pixels()),
        of(weight),
    ]
}

/// `work` on `config`'s run over the linear lights of `paths`, planned against `memory` for one
/// worker whatever the machine: what a stage holds grows with them, and which stage holds the most.
fn planned_in<T>(
    config: &AlignStackConfig,
    paths: &[PathBuf],
    ingest: &IngestConfig,
    memory: u64,
    work: impl FnOnce(&AlignStackRun<'_>, LightFiles<'_>) -> T,
) -> T {
    const WORKERS: usize = 1;
    let light_paths: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let mut run = config
        .begin(paths.len(), ingest, ProgressMonitor::unattended())
        .unwrap();
    run.ingest.budget = Budget::of_memory(memory, WORKERS);
    let files = LightFiles::linear(&light_paths, &run.ingest).unwrap();
    work(&run, files)
}

/// The least memory in which the lights of `paths` fit `config`'s run whole on a master of their
/// own size, which one of `master` does not fit.
fn between_tiers(config: &AlignStackConfig, paths: &[PathBuf], master: USize2) -> u64 {
    let ingest = IngestConfig::default();
    let fits = |memory: u64, master: Option<USize2>| {
        planned_in(config, paths, &ingest, memory, |run, files| {
            let shape = files.shape(&run.ingest).unwrap();
            let own = shape.desc.size();
            let shape = shape
                .on_master(master.unwrap_or(own), true)
                .drizzled(run.drizzle.as_ref())
                .unwrap();
            let budget = run.ingest.budget;
            let stages = shape.found_reference(run.combiner.planned(), budget.workers());
            RunPlan::of(paths.len(), 0, &stages, budget).is_whole()
        })
    };
    let (mut under, mut over) = (1, 1 << 40);
    while over - under > 1 {
        let middle = u64::midpoint(under, over);
        if fits(middle, None) {
            over = middle;
        } else {
            under = middle;
        }
    }
    assert!(!fits(over, Some(master)), "the larger master needs more");
    over
}

/// Three 160 × 140 lights of one field, the second 10 px to its left and the third 6 px below: the
/// union is 170 × 146 from 10 px left of the reference on, the common part 150 × 134 from 6 px
/// below its top, and what each shares with the reference's own frame is the same, bit for bit.
/// Beyond the reference the union holds the lights that reach there. A run from eight files, the
/// three lights in turn, gives the same stack on either tier, and where the larger master alone no
/// longer fits the memory whole; its drizzle covers the same frame at twice its scale.
#[test]
fn a_framing_moves_the_frame_and_not_the_stack() {
    let field = star_field(USize2::new(240, 220), 60, 4321).image;
    let size = USize2::new(160, 140);
    let lights = [(40, 40), (30, 40), (40, 46)].map(|at| window(&field, at, size, 1.0));
    let results = [Framing::Reference, Framing::Union, Framing::Common].map(|framing| {
        let result = stack(&plain(framing), lights.to_vec());
        assert_eq!(result.stacked_count(), 3, "{framing:?}");
        result
    });
    let origins = [(0, 0), (-10, 0), (0, 6)].map(IVec2::from);
    let sizes = [(160, 140), (170, 146), (150, 134)].map(USize2::from);
    for ((result, origin), size) in results.iter().zip(origins).zip(sizes) {
        assert_eq!(result.product.image.size(), size);
        assert!(
            matches!(
                result.lights()[0].registration,
                FrameRegistration::Reference { origin: stated } if stated == origin
            ),
            "{:?}",
            result.lights()[0].registration
        );
    }
    let [own, union, common] = results.map(|result| result.product);
    assert_eq!(region(&union, (10, 0), size), region(&own, (0, 0), size));
    let shared = USize2::new(150, 134);
    assert_eq!(
        region(&common, (0, 0), shared),
        region(&own, (0, 6), shared)
    );
    // Left of the reference is the second light alone, and below it the third.
    let coverage = union
        .coverage
        .as_ref()
        .unwrap()
        .to_plane(0, union.image.size());
    for (at, covered) in [
        ((4, 70), 1.0 / 3.0),
        ((80, 143), 1.0 / 3.0),
        ((80, 70), 1.0),
    ] {
        assert_eq!(coverage[at], covered, "{at:?}");
    }
    assert_eq!(coverage[(4, 143)], 0.0);

    let scratch = TempDir::new("lumos_framed");
    let paths: Vec<PathBuf> = lights
        .iter()
        .cycle()
        .take(8)
        .enumerate()
        .map(|(idx, light)| write_mono_cfa_light(scratch.path(), idx, light))
        .collect();
    let config = AlignStackConfig {
        drizzle: Some(DrizzleConfig::default()),
        ..plain(Framing::Union)
    };
    let between = between_tiers(&config, &paths, (170, 146).into());
    let mut expected: Option<AlignStackResult> = None;
    // Every light waits in memory and six of the warped ones do not, as the combine's narrowest
    // chunk of rows leaves room for two; or either tier holds both.
    let ingest = IngestConfig::with_cache_dir(scratch.join("cache"));
    for (memory, tiering) in [(u64::MAX, (0, 0)), (1, (8, 8)), (between, (0, 6))] {
        let result = planned_in(&config, &paths, &ingest, memory, |run, files| {
            run.stack(LightSource::Files(Box::new(files)))
        })
        .unwrap();
        let report = result.product.report.memory;
        assert_eq!(
            (report.parked_lights, report.spilled_frames),
            tiering,
            "{memory} B"
        );
        let drizzled = result.drizzled.as_ref().unwrap();
        assert_eq!(drizzled.image.size(), USize2::new(340, 292));
        if let Some(expected) = &expected {
            assert_same_stack(expected, &result, &format!("{memory} B"));
            assert_eq!(
                bits(drizzled.image.channel(0).pixels()),
                bits(
                    expected
                        .drizzled
                        .as_ref()
                        .unwrap()
                        .image
                        .channel(0)
                        .pixels()
                ),
                "{memory} B"
            );
        } else {
            expected = Some(result);
        }
    }
}

/// Two lights 200 px apart that each share 100 px with the reference between them share no pixel
/// with each other: they have a union, 200 px wider, and no common part.
#[test]
fn lights_with_nothing_in_common_have_no_common_frame() {
    let field = star_field(USize2::new(400, 200), 120, 99).image;
    let size = USize2::new(200, 200);
    let lights = [(100, 0), (0, 0), (200, 0)].map(|at| window(&field, at, size, 1.0));
    let union = stack(&plain(Framing::Union), lights.to_vec());
    assert_eq!(union.product.image.size(), USize2::new(400, 200));
    let error = plain(Framing::Common)
        .align_stack_images(
            lights.to_vec(),
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(matches!(error, AlignStackError::NoCommonArea), "{error:?}");
}

/// Two nights of two lights each, whose flats differ, the second's dark to half over its left
/// half but for three photosites of 0.01 there, 0.013 of its mean of 0.75 and so under the floor of
/// 0.1: one run calibrates each light by its night's flat, as the lights calibrated beforehand
/// stack, bit for bit, and its report counts the lights, and the three floored photosites once,
/// also when both nights share that flat.
#[test]
fn each_night_is_calibrated_by_its_own_masters() {
    let scratch = TempDir::new("lumos_nights");
    let base = star_field(USize2::new(160, 160), 40, 31).image;
    let frames =
        [(0.0, 0.0), (3.0, -2.0), (-4.0, 1.0), (2.0, 5.0)].map(|(x, y)| shifted(&base, x, y));
    let paths: Vec<PathBuf> = frames
        .iter()
        .enumerate()
        .map(|(idx, frame)| write_mono_cfa_light(scratch.path(), idx, frame))
        .collect();
    let masters = [1.0, 0.5].map(|left| {
        let mut flat: Vec<f32> = (0..160 * 160)
            .map(|pos| if pos % 160 < 80 { left } else { 1.0 })
            .collect();
        if left < 1.0 {
            for (x, y) in [(10, 20), (40, 90), (70, 150)] {
                flat[y * 160 + x] = 0.01;
            }
        }
        CalibrationMasters::from_images(
            CalibrationSet {
                flat: Some(make_cfa(base.size(), flat, CfaType::Mono)),
                bias: Some(constant_cfa(base.size(), 0.0, CfaType::Mono)),
                ..CalibrationSet::default()
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .unwrap()
    });
    let config = AlignStackConfig::default();
    let run = |groups: &[LightGroup<'_, PathBuf>]| {
        config
            .calibrate_align_stack_paths(
                CalibratedLights {
                    groups,
                    cosmic_ray: None,
                },
                &IngestConfig::default(),
                ProgressMonitor::unattended(),
            )
            .unwrap()
    };
    let nights = run(&[
        LightGroup {
            paths: &paths[..2],
            masters: &masters[0],
        },
        LightGroup {
            paths: &paths[2..],
            masters: &masters[1],
        },
    ]);
    assert_eq!(nights.stacked_count(), 4);

    let ctx = LoadCtx::default();
    let calibrated = paths
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            MosaicPreparation {
                masters: GroupMasters::from_iter([(4, &masters[idx / 2])]),
                cosmic_ray: None,
            }
            .prepare(
                ctx.cfa(path).unwrap(),
                MosaicLight {
                    idx,
                    path,
                    ctx: &ctx,
                    cosmic_ray: &mut CosmicRayDetector::new(),
                    drizzled: None,
                },
            )
            .unwrap()
            .loaded
            .image
        })
        .collect();
    assert_same_stack(&stack(&config, calibrated), &nights, "beforehand");

    let one_flat = run(&[LightGroup {
        paths: &paths,
        masters: &masters[0],
    }]);
    assert_ne!(
        bits(one_flat.product.image.channel(0).pixels()),
        bits(nights.product.image.channel(0).pixels()),
        "the second night's flat matters"
    );
    let report = nights.product.report.calibration.unwrap();
    assert_eq!(report.inferred_mono_lights, 4);
    assert_eq!(report.floored_flat_pixels, 3);
    let shared = run(&[
        LightGroup {
            paths: &paths[..2],
            masters: &masters[1],
        },
        LightGroup {
            paths: &paths[2..],
            masters: &masters[1],
        },
    ]);
    let report = shared.product.report.calibration.unwrap();
    assert_eq!(report.floored_flat_pixels, 3);

    let error = config
        .calibrate_align_stack_paths(
            CalibratedLights::<PathBuf> {
                groups: &[LightGroup {
                    paths: &[],
                    masters: &masters[0],
                }],
                cosmic_ray: None,
            },
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(matches!(error, AlignStackError::NoFrames), "{error:?}");
}

/// `image` through a box of 7 × 7, a field out of focus.
fn defocused(image: &LinearImage) -> LinearImage {
    let (width, height) = (image.width(), image.height());
    let plane = image.channel(0);
    let pixels = (0..width * height)
        .map(|pos| {
            let (x, y) = (pos % width, pos / width);
            let mut sum = 0.0;
            for row in y.saturating_sub(3)..(y + 4).min(height) {
                for col in x.saturating_sub(3)..(x + 4).min(width) {
                    sum += plane[(col, row)];
                }
            }
            sum / 49.0
        })
        .collect();
    LinearImage::from_interleaved(image.desc(), pixels)
}

/// Six lights of six fields, the first out of focus and left out by the filter: nothing registers,
/// and the error states a registration, not the filter that took one light of them.
#[test]
fn lights_that_do_not_register_are_the_reason_whatever_the_filter_took() {
    let mut lights: Vec<LinearImage> = (0..6)
        .map(|seed| star_field(USize2::new(256, 256), 40, 900 + seed).image)
        .collect();
    lights[0] = defocused(&lights[0]);
    let error = AlignStackConfig {
        // Under the spread of six fields, whose star counts differ.
        filter: Some(FrameFilter {
            max_score_deviation: Some(1.0),
            max_eccentricity_deviation: None,
        }),
        ..AlignStackConfig::default()
    }
    .align_stack_images(
        lights,
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    )
    .unwrap_err();
    let AlignStackError::AllFramesDropped { count: 5, first } = error else {
        panic!("{error:?}");
    };
    assert!(matches!(*first, DropReason::Unregistered(_)), "{first:?}");
}

/// Five lights of one field and a sixth out of focus: the filter leaves the sixth out by its star
/// width, with the value and the limit, and the stack is the one of the other five. Named as the
/// reference it stays, and without a filter it stacks too.
#[test]
fn a_filter_leaves_out_the_light_out_of_focus() {
    let base = base_field();
    let mut lights = [
        (0.0, 0.0),
        (3.0, -2.0),
        (-4.0, 1.0),
        (2.0, 5.0),
        (-1.0, -3.0),
    ]
    .map(|(x, y)| shifted(&base, x, y))
    .to_vec();
    let sharp = lights.clone();
    lights.insert(1, defocused(&base));

    let filter = Some(FrameFilter::default());
    let filtered = stack(
        &AlignStackConfig {
            filter,
            ..AlignStackConfig::default()
        },
        lights.clone(),
    );
    assert_eq!(filtered.dropped().collect::<Vec<_>>(), [1]);
    let FrameRegistration::Dropped(DropReason::Filtered {
        measure: FilterMeasure::Score,
        value,
        limit,
    }) = filtered.lights()[1].registration
    else {
        panic!("{:?}", filtered.lights()[1].registration);
    };
    assert!(value > limit, "{value} against {limit}");
    let expected = stack(&AlignStackConfig::default(), sharp);
    assert_eq!(
        bits(filtered.product.image.channel(0).pixels()),
        bits(expected.product.image.channel(0).pixels())
    );
    let sharp_idx = expected.reference();
    assert_eq!(
        filtered.reference(),
        sharp_idx + usize::from(sharp_idx >= 1)
    );

    let named = stack(
        &AlignStackConfig {
            filter,
            reference: Reference::Idx(1),
            ..AlignStackConfig::default()
        },
        lights.clone(),
    );
    assert_eq!((named.stacked_count(), named.reference()), (6, 1));
    let unfiltered = stack(&AlignStackConfig::default(), lights);
    assert_eq!(unfiltered.stacked_count(), 6);

    let refused = AlignStackConfig {
        filter: Some(FrameFilter {
            max_score_deviation: Some(0.0),
            ..FrameFilter::default()
        }),
        ..AlignStackConfig::default()
    }
    .align_stack_images(
        vec![base],
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    )
    .unwrap_err();
    assert!(
        matches!(
            &refused,
            AlignStackError::Config(AlignStackConfigError::Filter(invalid))
                if invalid.field == "max_score_deviation"
        ),
        "{refused:?}"
    );
}
