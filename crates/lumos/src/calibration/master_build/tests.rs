use std::path::{Path, PathBuf};
use std::sync::Mutex;

use common::{CancelToken, ErrorChain, MutexExt, TempDir, USize2};

use crate::calibration::calibration_component::CalibrationComponent;
use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::error::{CalibrationError, MasterBuildError};
use crate::calibration::master_build::MastersConfig;
use crate::calibration::master_cache::{MasterCache, MasterKey, MasterSlot};
use crate::calibration::master_role::MasterRole;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::ingest::ingest_config::IngestConfig;
use crate::internals::assertions::assert_close;
use crate::internals::cfa::{constant_cfa, make_cfa};
use crate::progress::progress_callback::ProgressCallback;
use crate::progress::progress_monitor::ProgressMonitor;

/// The builder stacks each role under its preset and takes the additive parts from every flat
/// before the combine, as `flats_are_calibrated_before_they_are_combined` does by hand: the bias,
/// then the flat-dark's dark signal scaled to the flat. The flat-darks are 1 s of the bias 1/32
/// plus 1/64 of dark signal; the flats are 2 s of the bias, twice that dark signal, and their
/// light. Taken from each flat, the bias leaves the dark signal, which scales by 2, so the flat
/// master's corner reads exactly 0.5 of its centre.
///
/// Its cache is read before each role is stacked and written once it is, under the key lumos
/// composes: it stores the bias, the flat-dark and the flats, the flats' key holding the other two
/// masters', and a dark it already holds is not stacked: the held one, at 0.01, is in the set
/// where the frames on disk read 0.5.
#[test]
fn the_builder_calibrates_the_flats_and_keeps_each_master() {
    #[derive(Debug, PartialEq)]
    struct Kept {
        role: MasterRole,
        frames: usize,
        key: MasterKey,
    }
    #[derive(Debug, Default)]
    struct Recorder {
        held_dark: Option<CfaImage>,
        stored: Mutex<Vec<Kept>>,
    }
    impl MasterCache for Recorder {
        fn load(&self, slot: &MasterSlot<'_>) -> Option<CfaImage> {
            (slot.role == MasterRole::Dark)
                .then(|| self.held_dark.clone())
                .flatten()
        }

        fn store(&self, slot: &MasterSlot<'_>, _: &CfaImage) {
            self.stored.lock_unpoisoned().push(Kept {
                role: slot.role,
                frames: slot.frames.len(),
                key: slot.key,
            });
        }
    }

    let size = USize2::new(8, 8);
    let offset = 1.0 / 32.0;
    let dir = TempDir::new("lumos-master-builder");
    let write = |name: &str, exposure: f64, value: &dyn Fn(usize) -> f32| -> PathBuf {
        let mut frame = make_cfa(
            size,
            (0..size.pixel_count()).map(value).collect(),
            CfaType::Mono,
        );
        frame.metadata.header.exposure_time = Some(exposure);
        let path = dir.join(name);
        frame.write_fits(&path).unwrap();
        path
    };
    let vignette = |i: usize| {
        let (x, y) = (i % 8, i / 8);
        if (x == 0 || x == 7) && (y == 0 || y == 7) {
            0.5
        } else {
            1.0
        }
    };
    let dark_per_second = 1.0 / 64.0;
    let bias: Vec<PathBuf> = (0..2)
        .map(|idx| write(&format!("bias_{idx}.fits"), 0.0, &|_| offset))
        .collect();
    let flat_darks: Vec<PathBuf> = (0..2)
        .map(|idx| {
            write(&format!("flat_dark_{idx}.fits"), 1.0, &|_| {
                offset + dark_per_second
            })
        })
        .collect();
    let flats: Vec<PathBuf> = [0.5f32, 0.25]
        .into_iter()
        .enumerate()
        .map(|(idx, level)| {
            write(&format!("flat_{idx}.fits"), 2.0, &|i| {
                offset + 2.0 * dark_per_second + level * vignette(i)
            })
        })
        .collect();
    let darks = vec![write("dark.fits", 2.0, &|_| 0.5)];
    let mut held_dark = constant_cfa(size, 0.01, CfaType::Mono);
    held_dark
        .metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    let cache = Recorder {
        held_dark: Some(held_dark),
        ..Recorder::default()
    };
    let masters = CalibrationMasters::build(
        CalibrationSet {
            dark: darks.as_slice(),
            flat: flats.as_slice(),
            bias: bias.as_slice(),
            flat_dark: flat_darks.as_slice(),
        },
        &MastersConfig {
            hot_sigma: SigmaThreshold::DEFAULT,
            cache: Some(&cache),
        },
        &IngestConfig::with_cache_dir(dir.join("cache")),
        ProgressMonitor::unattended(),
    )
    .unwrap();
    let built: Vec<_> = masters.masters().collect();
    let [
        (MasterRole::Dark, dark),
        (MasterRole::Flat, flat),
        (MasterRole::Bias, _),
    ] = built[..]
    else {
        panic!("{built:?}");
    };
    assert_eq!(flat.data()[(0, 0)] / flat.data()[(3, 3)], 0.5);
    assert_eq!(
        dark.data().pixels(),
        &[0.01; 64],
        "the held dark is in the set"
    );
    let stored = cache.stored.lock_unpoisoned();
    assert_eq!(
        stored
            .iter()
            .map(|kept| (kept.role, kept.frames))
            .collect::<Vec<_>>(),
        [
            (MasterRole::Bias, 2),
            (MasterRole::FlatDark, 2),
            (MasterRole::Flat, 2)
        ]
    );
    let ingest = IngestConfig::with_cache_dir(dir.join("cache"));
    let key = |frames: &[PathBuf], role, subtracted: &[MasterKey]| {
        let frames: Vec<&Path> = frames.iter().map(PathBuf::as_path).collect();
        MasterKey::of(role, &frames, &ingest, subtracted).unwrap()
    };
    let (bias_key, flat_dark_key) = (
        key(&bias, MasterRole::Bias, &[]),
        key(&flat_darks, MasterRole::FlatDark, &[]),
    );
    assert_eq!(
        stored.iter().map(|kept| kept.key).collect::<Vec<_>>(),
        [
            bias_key,
            flat_dark_key,
            key(&flats, MasterRole::Flat, &[bias_key, flat_dark_key])
        ]
    );
}

/// Flat-darks and flats of 1 s at ISO 100 beside a bias at ISO 800: the flat-dark keeps its bias,
/// and each flat loses it alone. Over two pixels of vignetting (3/4, 1) the flats read
/// `0.5·v + 3/64` and the flat-darks 3/64, so the divisor is `v` over its mean 7/8, (6/7, 8/7).
/// Flats of 2 s are refused: the bias in the flat-dark does not scale to them.
#[test]
fn a_bias_of_another_setting_than_the_flat_darks_leaves_them_whole() {
    let dir = TempDir::new("lumos-master-build-settings");
    let write = |name: &str, samples: [f32; 2], iso, exposure| -> Vec<PathBuf> {
        (0..2)
            .map(|idx| {
                let mut frame = make_cfa(USize2::new(2, 1), samples.to_vec(), CfaType::Mono);
                frame.metadata.header.iso = Some(iso);
                frame.metadata.header.exposure_time = Some(exposure);
                let path = dir.join(format!("{name}_{idx}.fits"));
                frame.write_fits(&path).unwrap();
                path
            })
            .collect()
    };
    let offset = 3.0 / 64.0;
    let bias = write("bias", [1.0 / 32.0; 2], 800, 0.0);
    let flat_darks = write("flat_dark", [offset; 2], 100, 1.0);
    let build = |flats: &[PathBuf]| {
        CalibrationMasters::build(
            CalibrationSet {
                dark: &[],
                flat: flats,
                bias: &bias,
                flat_dark: &flat_darks,
            },
            &MastersConfig::default(),
            &IngestConfig::with_cache_dir(dir.join("cache")),
            ProgressMonitor::unattended(),
        )
    };
    let samples = [0.375 + offset, 0.5 + offset];
    let masters = build(&write("flat", samples, 100, 1.0)).unwrap();
    let (_, divisor) = masters
        .masters()
        .find(|&(role, _)| role == MasterRole::Flat)
        .unwrap();
    for (pixel, expected) in [6.0 / 7.0, 8.0 / 7.0].into_iter().enumerate() {
        assert_close!(
            divisor.data()[pixel],
            expected,
            2.0 * f32::EPSILON * expected,
            "pixel {pixel}"
        );
    }
    let error = build(&write("long_flat", samples, 100, 2.0)).unwrap_err();
    assert!(
        ErrorChain::new(&error)
            .to_string()
            .contains("the flat-dark master does not match the flat master"),
        "{error:?}"
    );
}

/// A cancel inside a role's stack reaches the caller as the build's own cancel, as one between
/// roles does, not as a failed stack. Here a cache cancels the build as it is read for the bias,
/// whose two frames are then stacked under the cancel.
#[test]
fn a_cancel_inside_a_stack_is_the_builds_cancel() {
    #[derive(Debug)]
    struct Cancelling(CancelToken);
    impl MasterCache for Cancelling {
        fn load(&self, _: &MasterSlot<'_>) -> Option<CfaImage> {
            self.0.cancel();
            None
        }

        fn store(&self, _: &MasterSlot<'_>, _: &CfaImage) {}
    }

    let dir = TempDir::new("lumos-master-build-cancel");
    let bias: Vec<PathBuf> = (0..2)
        .map(|idx| {
            let path = dir.join(format!("bias_{idx}.fits"));
            constant_cfa(USize2::new(8, 8), 1.0 / 32.0, CfaType::Mono)
                .write_fits(&path)
                .unwrap();
            path
        })
        .collect();
    let cancel = CancelToken::new();
    let error = CalibrationMasters::build(
        CalibrationSet {
            dark: &[],
            flat: &[],
            bias: bias.as_slice(),
            flat_dark: &[],
        },
        &MastersConfig {
            hot_sigma: SigmaThreshold::DEFAULT,
            cache: Some(&Cancelling(cancel.clone())),
        },
        &IngestConfig::with_cache_dir(dir.join("cache")),
        ProgressMonitor::new(ProgressCallback::default(), cancel),
    )
    .unwrap_err();
    assert!(matches!(error, MasterBuildError::Cancelled), "{error:?}");
}

/// Frames of another area than the flat-darks' and the flats' are refused as a set of masters is,
/// not read past the end of the smaller: a 4 × 4 bias against 8 × 8, and the other way round.
#[test]
fn a_bias_of_another_area_than_the_flat_darks_is_refused() {
    let dir = TempDir::new("lumos-master-build-areas");
    let write = |name: String, side: usize, level: f32| {
        let path = dir.join(name);
        constant_cfa(USize2::new(side, side), level, CfaType::Mono)
            .write_fits(&path)
            .unwrap();
        path
    };
    for (bias_side, side) in [(4, 8), (8, 4)] {
        let frames = |role: &str, side, level| {
            [0, 1].map(|idx| write(format!("{role}{side}_{idx}.fits"), side, level))
        };
        let error = CalibrationMasters::build(
            CalibrationSet {
                dark: &[],
                flat: frames("flat", side, 0.5).as_slice(),
                bias: frames("bias", bias_side, 0.01).as_slice(),
                flat_dark: frames("flat_dark", side, 0.02).as_slice(),
            },
            &MastersConfig::default(),
            &IngestConfig::with_cache_dir(dir.join("cache")),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
        let MasterBuildError::Calibration(error) = error else {
            panic!("{error:?}");
        };
        assert_eq!(
            error,
            CalibrationError::SizeMismatch {
                component: CalibrationComponent::Master(MasterRole::Bias),
                expected: USize2::new(side, side),
                master: USize2::new(bias_side, bias_side),
            }
        );
    }
}

/// Flat-darks with no flat are refused before any frame is read: the paths name no files. A set
/// of masters is refused the same way.
#[test]
fn flat_darks_without_flats_are_refused() {
    let dir = TempDir::new("lumos-master-build-flat-darks");
    let flat_darks = [dir.join("a.fits"), dir.join("b.fits")];
    let error = CalibrationMasters::build(
        CalibrationSet {
            dark: &[],
            flat: &[],
            bias: &[],
            flat_dark: flat_darks.as_slice(),
        },
        &MastersConfig::default(),
        &IngestConfig::with_cache_dir(dir.join("cache")),
        ProgressMonitor::unattended(),
    )
    .unwrap_err();
    assert!(
        matches!(
            error,
            MasterBuildError::Calibration(CalibrationError::FlatDarksWithoutFlats { count: 2 })
        ),
        "{error:?}"
    );
    let size = USize2::new(4, 4);
    assert_eq!(
        CalibrationMasters::from_images(
            CalibrationSet {
                flat_dark: Some(constant_cfa(size, 0.01, CfaType::Mono)),
                ..Default::default()
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .unwrap_err(),
        CalibrationError::FlatDarksWithoutFlats { count: 1 }
    );
}
