use std::path::PathBuf;

use common::{TempDir, USize2};

use crate::calibration::error::MasterStackError;
use crate::calibration::master_role::MasterRole;
use crate::calibration::master_stack::MasterStack;
use crate::calibration::subtraction;
use crate::calibration::subtractor::Subtractor;
use crate::combine::error::StackError;
use crate::combine::rejection::Rejection;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::small_n::SmallN;
use crate::frame::capture_condition::CaptureCondition;
use crate::frame::error::ConditionMismatch;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::ingest::ingest_config::IngestConfig;
use crate::internals::cfa::{constant_cfa, make_cfa};
use crate::progress::progress_monitor::ProgressMonitor;

#[test]
fn a_master_stack_rejects_an_invalid_config_before_reading_anything() {
    // `MasterStack` loads its own CFA set, so its gate is checked on its own. A NaN sigma rejects
    // every sample and yields a silently black master; a negative one inverts the clip band. Both
    // must be reported as configuration errors. A path in a fresh empty directory names no file.
    let dir = TempDir::new("lumos-invalid-config");
    let missing = [dir.join("missing.fits")];

    for rejection in [Rejection::sigma_clip(f32::NAN), Rejection::sigma_clip(-1.0)] {
        let config = StackConfig {
            combine: Combine::RejectedMean {
                rejection,
                small_n: Some(SmallN::median_below(5)),
                trails: None,
            },
            ..StackConfig::bias_or_dark()
        };
        let error = MasterStack {
            paths: &missing,
            role: MasterRole::Dark,
            config,
            ingest: &IngestConfig::default(),
            subtract: &[],
        }
        .run(ProgressMonitor::unattended())
        .unwrap_err();
        assert!(
            matches!(
                error,
                MasterStackError::Stack(StackError::Config(invalid)) if invalid.field == "sigma.low"
            ),
            "expected the config to be rejected, got {error:?}"
        );
    }

    // Reported from the config alone: the paths are never opened.
    let error = MasterStack {
        paths: &missing,
        role: MasterRole::Dark,
        config: StackConfig::bias_or_dark(),
        ingest: &IngestConfig::default(),
        subtract: &[],
    }
    .run(ProgressMonitor::unattended())
    .unwrap_err();
    assert!(
        !matches!(error, MasterStackError::Stack(StackError::Config(_))),
        "a valid config must get past validation and fail on the missing file, got {error:?}"
    );
}

/// Each flat takes its bias before the flats are normalized and combined. Two 8 × 8 flats of a
/// field `f` that is 1 everywhere but 0.5 at the four corners, at 0.25·f and 0.5·f, both on an
/// offset of 1/32, with that offset as the bias. The dimmer flat is the reference whether the two
/// noiseless frames' noise estimates tie, the first winning, or follow their structure.
/// - Subtracted per frame they are 0.25·f and 0.5·f; the second's median 0.5 against the first's
///   0.25 gives it gain 1/2, and the mean is 0.25·f: a corner reads half the centre, exactly.
/// - Normalized first, the medians are 0.28125 and 0.53125, and the second's gain 9/17 scales its
///   offset too. The centre averages to 0.28125 and a corner to (0.15625 + 0.28125·9/17)/2 =
///   0.152574; less the offset, a corner reads 0.121324/0.25 = 0.4853 of the centre: a vignetting
///   residual of −2.9%.
///
/// Both on the memory tier and on the disk tier, which spills the subtracted frames for the run.
#[test]
fn flats_are_calibrated_before_they_are_combined() {
    let size = USize2::new(8, 8);
    let offset = 1.0 / 32.0;
    let field = |x: usize, y: usize| {
        if (x == 0 || x == 7) && (y == 0 || y == 7) {
            0.5
        } else {
            1.0
        }
    };
    let dir = TempDir::new("lumos-flat-calibration");
    let paths: Vec<PathBuf> = [0.25f32, 0.5]
        .into_iter()
        .enumerate()
        .map(|(idx, level)| {
            let flat = make_cfa(
                size,
                (0..size.pixel_count())
                    .map(|i| offset + level * field(i % 8, i / 8))
                    .collect(),
                CfaType::Mono,
            );
            let path = dir.join(format!("flat_{idx}.fits"));
            flat.write_fits(&path).unwrap();
            path
        })
        .collect();
    let bias = constant_cfa(size, offset, CfaType::Mono);
    let corner_over_centre = |master: &CfaImage| master.data()[(0, 0)] / master.data()[(3, 3)];
    for memory_override in [None, Some(1)] {
        let config = StackConfig {
            combine: Combine::RejectedMean {
                rejection: Rejection::sigma_clip(2.5),
                small_n: None,
                trails: None,
            },
            ..StackConfig::flat()
        };
        let ingest = IngestConfig {
            memory_override,
            cache_dir: dir.join("cache"),
            ..IngestConfig::default()
        };
        let calibrated = MasterStack {
            paths: &paths,
            role: MasterRole::Flat,
            config,
            ingest: &ingest,
            subtract: &[Subtractor {
                role: MasterRole::Bias,
                master: &bias,
            }],
        }
        .run(ProgressMonitor::unattended())
        .unwrap();
        assert_eq!(
            calibrated.metadata.derived.calibration(),
            CalibrationState::BIAS
        );
        assert_eq!(corner_over_centre(&calibrated), 0.5, "{memory_override:?}");

        let late = MasterStack {
            paths: &paths,
            role: MasterRole::Flat,
            config,
            ingest: &ingest,
            subtract: &[],
        }
        .run(ProgressMonitor::unattended())
        .unwrap();
        let late = subtraction::without_own_bias(MasterRole::Flat, late, Some(&bias)).unwrap();
        let ratio = corner_over_centre(&late);
        assert!(
            (ratio - 0.4853).abs() < 1e-4,
            "{memory_override:?}: {ratio}"
        );
    }
}

/// A master states the exposure and temperature its frames share; the frames of a dark have to
/// share the exposure, and a temperature they disagree on is warned of. Mono 4 × 4 frames on disk:
/// - darks of 120, 300 and 300 s are refused at frame 1, the first outside 1% of frame 0's 120 s;
/// - darks of 300 and 301 s at −10 and −10.5 °C agree, and the master states their means, 300.5 s
///   and −10.25 °C;
/// - darks of 300 s at −10 and −7 °C, 3 °C apart, stack, and the master states no temperature;
/// - flats of 1 and 2 s are a flat's business: they stack, and the master states no exposure;
/// - the same flats, the second with no stated temperature, each take a bias-free flat-dark of 1 s
///   at −10 °C: the master records the temperature as unverified, though frame 0, whose metadata
///   it keeps, compared it;
/// - biases at gain 120 and 100 are refused at frame 1, every master's frames sharing one setting;
///   flats at gain 120, one of them stating its offset, stack to a master stating gain 120 and no
///   offset;
/// - flats at gain 120 and 100, whose zero medians give the multiplicative normalization no ratio,
///   are refused for their gains, which are checked before the norms are measured; at one gain
///   they are refused for the median.
#[test]
fn dark_frames_share_one_exposure() {
    let dir = TempDir::new("lumos-master-conditions");
    let write_level = |name: &str,
                       level: f32,
                       frames: &[(f64, Option<f64>)],
                       setting: &[(Option<f64>, Option<i32>)]|
     -> Vec<PathBuf> {
        frames
            .iter()
            .enumerate()
            .map(|(idx, &(exposure, temperature))| {
                let mut frame = constant_cfa(USize2::new(4, 4), level, CfaType::Mono);
                frame.metadata.header.exposure_time = Some(exposure);
                frame.metadata.header.ccd_temp = temperature;
                if let Some(&(gain, offset)) = setting.get(idx) {
                    frame.metadata.header.gain = gain;
                    frame.metadata.header.offset = offset;
                }
                let path = dir.join(format!("{name}_{idx}.fits"));
                frame.write_fits(&path).unwrap();
                path
            })
            .collect()
    };
    let write_set =
        |name: &str, frames: &[(f64, Option<f64>)], setting: &[(Option<f64>, Option<i32>)]| {
            write_level(name, 0.25, frames, setting)
        };
    let write = |name: &str, frames: &[(f64, Option<f64>)]| write_set(name, frames, &[]);
    let stack = |paths: &[PathBuf], role: MasterRole, subtract: &[Subtractor<'_>]| {
        MasterStack {
            paths,
            role,
            config: role.stack_config(),
            ingest: &IngestConfig::default(),
            subtract,
        }
        .run(ProgressMonitor::unattended())
    };

    let mixed = write(
        "mixed",
        &[
            (120.0, Some(-10.0)),
            (300.0, Some(-10.0)),
            (300.0, Some(-10.0)),
        ],
    );
    let error = stack(&mixed, MasterRole::Dark, &[]).unwrap_err();
    assert!(
        matches!(
            error,
            MasterStackError::Conditions {
                role: MasterRole::Dark,
                source: ConditionMismatch {
                    condition: CaptureCondition::Exposure,
                    idx: 1,
                    value: 300.0,
                    reference_idx: 0,
                    reference: 120.0,
                },
            }
        ),
        "{error:?}"
    );

    let agreeing = write("agreeing", &[(300.0, Some(-10.0)), (301.0, Some(-10.5))]);
    let master = stack(&agreeing, MasterRole::Dark, &[]).unwrap();
    assert_eq!(master.metadata.header.exposure_time, Some(300.5));
    assert_eq!(master.metadata.header.ccd_temp, Some(-10.25));

    let drifting = write("drifting", &[(300.0, Some(-10.0)), (300.0, Some(-7.0))]);
    let master = stack(&drifting, MasterRole::Dark, &[]).unwrap();
    assert_eq!(master.metadata.header.exposure_time, Some(300.0));
    assert_eq!(master.metadata.header.ccd_temp, None);

    let flats = write("flats", &[(1.0, Some(-10.0)), (2.0, Some(-10.0))]);
    let master = stack(&flats, MasterRole::Flat, &[]).unwrap();
    assert_eq!(master.metadata.header.exposure_time, None);
    assert_eq!(master.metadata.header.ccd_temp, Some(-10.0));
    assert_eq!(master.metadata.derived.dark_comparison(), None);

    let mut flat_dark = constant_cfa(USize2::new(4, 4), 0.031_25, CfaType::Mono);
    flat_dark.metadata.header.exposure_time = Some(1.0);
    flat_dark.metadata.header.ccd_temp = Some(-10.0);
    flat_dark
        .metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    let silent = write("silent", &[(1.0, Some(-10.0)), (2.0, None)]);
    let master = stack(
        &silent,
        MasterRole::Flat,
        &[Subtractor {
            role: MasterRole::FlatDark,
            master: &flat_dark,
        }],
    )
    .unwrap();
    assert_eq!(
        master.metadata.derived.calibration(),
        CalibrationState::THERMAL
    );
    // The second frame shares no temperature with the flat-dark: the stack's record is the union
    // of the frames', its temperature uncompared.
    assert_eq!(
        master.metadata.derived.dark_comparison(),
        Some(DarkComparison::UNSHARED_TEMPERATURE)
    );

    let biases = write_set(
        "biases",
        &[(0.0, None), (0.0, None)],
        &[(Some(120.0), None), (Some(100.0), None)],
    );
    let error = stack(&biases, MasterRole::Bias, &[]).unwrap_err();
    assert!(
        matches!(
            error,
            MasterStackError::Conditions {
                role: MasterRole::Bias,
                source: ConditionMismatch {
                    condition: CaptureCondition::Gain,
                    idx: 1,
                    value: 100.0,
                    reference_idx: 0,
                    reference: 120.0,
                },
            }
        ),
        "{error:?}"
    );
    let set_flats = write_set(
        "set_flats",
        &[(1.0, None), (1.0, None)],
        &[(Some(120.0), Some(30)), (Some(120.0), None)],
    );
    let master = stack(&set_flats, MasterRole::Flat, &[]).unwrap();
    assert_eq!(master.metadata.header.gain, Some(120.0));
    assert_eq!(master.metadata.header.offset, None);

    let dark_flats = |name: &str, second_gain: f64| {
        let paths = write_level(
            name,
            0.0,
            &[(1.0, None), (1.0, None)],
            &[(Some(120.0), None), (Some(second_gain), None)],
        );
        stack(&paths, MasterRole::Flat, &[]).unwrap_err()
    };
    let error = dark_flats("two_faults", 100.0);
    assert!(
        matches!(
            error,
            MasterStackError::Conditions {
                role: MasterRole::Flat,
                source: ConditionMismatch {
                    condition: CaptureCondition::Gain,
                    idx: 1,
                    ..
                },
            }
        ),
        "{error:?}"
    );
    let error = dark_flats("one_fault", 120.0);
    assert!(
        matches!(
            error,
            MasterStackError::Stack(StackError::NonPositiveMedian { .. })
        ),
        "{error:?}"
    );
}
