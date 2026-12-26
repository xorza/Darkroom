//! The registered pipeline: lights from files through
//! `AlignStackConfig::calibrate_align_stack_paths`, and lights held in memory through
//! `AlignStackConfig::align_stack_images`.

use lumos::{
    AlignStackConfig, CalibratedLights, CalibrationMasters, CosmicRayConfig, DrizzleConfig,
    Framing, LightGroup, LinearImage, ProgressMonitor, Reference, RunReport,
};

use crate::alone::alone;
use crate::budget::Budget;
use crate::flat;
use crate::session::Session;
use crate::star_field::{Layout, StarField};

const SIDE: usize = 160;
const LIGHTS: usize = 4;
const STARS: usize = 40;
const SPILLED: Budget = Budget::kib(4608);

/// `AlignStackConfig::calibrate_align_stack_paths` of `lights` mosaics of `side` calibrated by
/// `masters` under `config` at `budget`, the case named `label`.
#[derive(Debug)]
struct Mosaics<'a> {
    label: &'a str,
    side: usize,
    lights: usize,
    budget: Budget,
    config: &'a AlignStackConfig,
    masters: &'a CalibrationMasters,
    cosmic_ray: Option<&'a CosmicRayConfig>,
}

impl Mosaics<'_> {
    fn report(self) -> RunReport {
        let Self {
            label,
            side,
            lights,
            budget,
            config,
            masters,
            cosmic_ray,
        } = self;
        let session = Session::new("lumos_budget_registered");
        let paths =
            StarField::new(side, STARS, 0x5EED).expose(session.scratch(), lights, Layout::Mosaic);
        let ingest = session.ingest(budget);
        let run = session.measure(|| {
            config
                .calibrate_align_stack_paths(
                    CalibratedLights {
                        groups: &[LightGroup {
                            paths: &paths,
                            masters,
                        }],
                        cosmic_ray,
                    },
                    &ingest,
                    ProgressMonitor::unattended(),
                )
                .unwrap()
        });
        let result = run.value;
        assert_eq!(
            result.stacked_count(),
            lights,
            "{label}: every light registers"
        );
        assert_eq!(result.drizzled.is_some(), config.drizzle.is_some());
        budget.assert_held(label, run.peak_bytes, &result.product.report);
        result.product.report
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Tiering {
    parked_lights: u64,
    spilled_frames: u64,
    overcommit_bytes: u64,
}

impl Tiering {
    const fn of(report: &RunReport) -> Self {
        Self {
            parked_lights: report.memory.parked_lights,
            spilled_frames: report.memory.spilled_frames,
            overcommit_bytes: report.memory.overcommit_bytes,
        }
    }
}

/// With the reference found, every light is prepared and parked before any registers: on disk those
/// that do not fit, and read back to be warped. The budget holds every stage's smallest step, so
/// the run reports no excess and keeps to the budget itself.
///
/// Of its 3 538 944 B, two workers' detectors leave room for two of the lights. A warped one holds
/// 21 B a pixel and its gain, 557 772 B; the combine its output, 41 B a pixel, and 64 rows of four
/// frames twice, 1 049 600 + 1 720 320 B, which leaves one of them.
#[test]
fn a_spilled_run_that_finds_its_reference_stays_within_its_budget() {
    alone(|| {
        let report = Mosaics {
            label: "found, spilled",
            side: SIDE,
            lights: LIGHTS,
            budget: SPILLED,
            config: &AlignStackConfig::default(),
            masters: &CalibrationMasters::default(),
            cosmic_ray: None,
        }
        .report();
        assert_eq!(
            Tiering::of(&report),
            Tiering {
                parked_lights: 2,
                spilled_frames: 3,
                overcommit_bytes: 0,
            }
        );
    });
}

/// With the reference named, each light is prepared, registered, fitted and stored in one pass, and
/// none is parked. That pass is the smallest step of the run, so its budget is a larger one.
#[test]
fn a_spilled_run_with_a_named_reference_stays_within_its_budget() {
    alone(|| {
        let config = AlignStackConfig {
            reference: Reference::Idx(1),
            ..AlignStackConfig::default()
        };
        let report = Mosaics {
            label: "named, spilled",
            side: SIDE,
            lights: LIGHTS,
            budget: Budget::mib(6),
            config: &config,
            masters: &CalibrationMasters::default(),
            cosmic_ray: None,
        }
        .report();
        assert_eq!(
            Tiering::of(&report),
            Tiering {
                parked_lights: 0,
                spilled_frames: LIGHTS as u64,
                overcommit_bytes: 0,
            }
        );
    });
}

/// A box around every light is larger than a light, and it takes the reference warped onto it too:
/// each is known once the lights are registered, and the run keeps to its budget still. No larger
/// frame stays beside the combine's smallest chunk of them.
#[test]
fn a_run_framed_around_its_lights_stays_within_its_budget() {
    let config = AlignStackConfig {
        framing: Framing::Union,
        ..AlignStackConfig::default()
    };
    alone(|| {
        for (label, budget, parked, spilled) in [
            ("union, spilled", SPILLED, 2, LIGHTS as u64),
            ("union, resident", Budget::mib(48), 0, 0),
        ] {
            let report = Mosaics {
                label,
                side: SIDE,
                lights: LIGHTS,
                budget,
                config: &config,
                masters: &CalibrationMasters::default(),
                cosmic_ray: None,
            }
            .report();
            assert_eq!(
                Tiering::of(&report),
                Tiering {
                    parked_lights: parked,
                    spilled_frames: spilled,
                    overcommit_bytes: 0,
                }
            );
        }
    });
}

/// A run that drizzles its mosaics keeps each beside its light, on the disk where it spills, and
/// holds the sums of an output twice a light's side beside the stack: the largest step of the run,
/// and more than the budgets above. A budget with no room for a mosaic beside it still keeps every
/// light until its warp.
#[test]
fn a_run_that_drizzles_stays_within_its_budget() {
    let config = AlignStackConfig {
        drizzle: Some(DrizzleConfig::default()),
        ..AlignStackConfig::default()
    };
    alone(|| {
        for (label, budget, spilled) in [
            ("drizzled, spilled", Budget::mib(9), LIGHTS as u64),
            ("drizzled, resident", Budget::mib(48), 0),
        ] {
            let report = Mosaics {
                label,
                side: SIDE,
                lights: LIGHTS,
                budget,
                config: &config,
                masters: &CalibrationMasters::default(),
                cosmic_ray: None,
            }
            .report();
            assert_eq!(
                Tiering::of(&report),
                Tiering {
                    parked_lights: 0,
                    spilled_frames: spilled,
                    overcommit_bytes: 0,
                }
            );
        }
    });
}

/// The cosmic-ray pass over each mosaic holds its masks and its scratch beside the mosaic, the
/// largest step of the run: two lights of 128², the pass being slow to test on more, wait on the
/// disk, and their warped frames fit whole beside every later step.
#[test]
fn a_spilled_run_cleaned_of_cosmic_rays_stays_within_its_budget() {
    alone(|| {
        let report = Mosaics {
            label: "cosmic rays, spilled",
            side: 128,
            lights: 2,
            budget: Budget::kib(2624),
            config: &AlignStackConfig::default(),
            masters: &CalibrationMasters::default(),
            cosmic_ray: Some(&CosmicRayConfig::default()),
        }
        .report();
        assert_eq!(
            Tiering::of(&report),
            Tiering {
                parked_lights: 2,
                spilled_frames: 0,
                overcommit_bytes: 0,
            }
        );
    });
}

/// A set that fits stays resident, all of it inside the budget.
#[test]
fn a_resident_run_stays_within_its_budget() {
    alone(|| {
        let report = Mosaics {
            label: "found, resident",
            side: SIDE,
            lights: LIGHTS,
            budget: Budget::mib(32),
            config: &AlignStackConfig::default(),
            masters: &CalibrationMasters::default(),
            cosmic_ray: None,
        }
        .report();
        assert_eq!(
            Tiering::of(&report),
            Tiering {
                parked_lights: 0,
                spilled_frames: 0,
                overcommit_bytes: 0,
            }
        );
    });
}

/// Lights the caller decoded before the run were in memory before it read the machine: what the
/// run adds to them stays within its budget.
#[test]
fn held_lights_add_no_more_than_the_budget() {
    alone(|| {
        let session = Session::new("lumos_budget_held");
        let budget = Budget::mib(16);
        let ingest = session.ingest(budget);
        let field = StarField::new(SIDE, STARS, 0x5EED);
        let lights: Vec<LinearImage> = (0..LIGHTS).map(|idx| field.frame(idx)).collect();
        let run = session.measure(|| {
            AlignStackConfig::default()
                .align_stack_images(lights, &ingest, ProgressMonitor::unattended())
                .unwrap()
        });
        assert_eq!(run.value.stacked_count(), LIGHTS);
        budget.assert_held("held", run.peak_bytes, &run.value.product.report);
    });
}

/// Lights a flat divided carry its gain, warped onto each light's grid and stored beside it:
/// resident, the run holds no more than its plan expected; spilled, no more than its budget.
#[test]
fn a_flat_divided_run_stays_within_its_budget() {
    alone(|| {
        // The first session builds the pool, before the masters' build first uses it.
        let _pool = Session::new("lumos_budget_flat_masters");
        let masters = flat::masters(SIDE);
        for (label, budget, spilled) in [
            ("flat, resident", Budget::mib(32), 0),
            ("flat, spilled", SPILLED, 3),
        ] {
            let report = Mosaics {
                label,
                side: SIDE,
                lights: LIGHTS,
                budget,
                config: &AlignStackConfig::default(),
                masters: &masters,
                cosmic_ray: None,
            }
            .report();
            assert_eq!(report.memory.spilled_frames, spilled, "{label}");
            assert_eq!(report.memory.overcommit_bytes, 0, "{label}");
        }
    });
}
