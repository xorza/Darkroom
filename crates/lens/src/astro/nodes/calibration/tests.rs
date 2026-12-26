use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use common::{Buffer2, CancelToken, MutexExt, TempDir, fs};
use lumos::{
    CalibrationSet, CfaImage, CfaType, ImageMetadata, MasterBuildError, MasterCache, MasterKey,
    MasterRole, MasterSlot, SigmaThreshold,
};

use crate::astro::config::fits_full_scale::FitsFullScale;
use crate::astro::config::sensor::SensorChoice;
use crate::astro::nodes::calibration::{CacheError, Caching, MastersFolder, MastersRequest};

/// The files `names` in `dir`, no images: a key reads their identities alone.
fn frames_in(dir: &TempDir, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, name.as_bytes()).unwrap();
            path
        })
        .collect()
}

fn dark(level: f32) -> CfaImage {
    CfaImage::from_plane(
        Buffer2::new_filled((4, 4), level),
        CfaType::Mono,
        ImageMetadata::default(),
    )
}

/// A master is kept in the `masters` folder beside its frames, that file alone, and read back under
/// the key it was stored with and no other; one of another key replaces it.
#[test]
fn a_master_is_read_back_under_its_key_alone() {
    let dir = TempDir::new("lens-master-cache");
    let paths = frames_in(&dir, &["a.raf", "b.raf"]);
    let (a, b) = ([paths[0].as_path()], [paths[1].as_path()]);
    let slot = |frames| MasterSlot {
        role: MasterRole::Dark,
        frames,
        key: lumos_key(frames),
    };
    let cancel = CancelToken::never();
    let cache = MastersFolder::new(&cancel);
    let load = |frames| cache.load(&slot(frames)).map(|kept| kept.data().clone());

    assert_eq!(load(&a), None);
    cache.store(&slot(&a), &dark(0.1));
    let folder = dir.join("masters");
    let held = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(held, [folder.join("master_dark.fits")]);
    assert_eq!(load(&a), Some(dark(0.1).data().clone()));
    assert_eq!(load(&b), None);
    cache.store(&slot(&b), &dark(0.2));
    assert_eq!(load(&a), None);
    assert_eq!(load(&b), Some(dark(0.2).data().clone()));
    assert!(cache.failures.lock_unpoisoned().is_empty());
}

/// What this app did not keep is neither read nor replaced: a file that is no FITS, an image
/// without a key, and a folder of the master's name.
#[test]
fn a_file_of_somebody_elses_is_left_as_it_is() {
    let dir = TempDir::new("lens-master-foreign");
    let paths = frames_in(&dir, &["a.raf"]);
    let frames = [paths[0].as_path()];
    let slot = MasterSlot {
        role: MasterRole::Dark,
        frames: &frames,
        key: lumos_key(&frames),
    };
    let path = dir.join("masters/master_dark.fits");
    fs::create_dir(dir.join("masters")).unwrap();
    let refused = || {
        let cancel = CancelToken::never();
        let mut cache = MastersFolder::new(&cancel);
        assert!(cache.load(&slot).is_none());
        cache.store(&slot, &dark(0.1));
        let failures = mem::take(cache.failures.get_mut_unpoisoned());
        assert!(
            matches!(&*failures, [CacheError::NotOurs { path: at }] if *at == path),
            "{failures:?}"
        );
    };
    fs::write(&path, b"mine").unwrap();
    refused();
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    dark(0.3).write_fits(&path).unwrap();
    let image = fs::read(&path).unwrap();
    refused();
    assert_eq!(fs::read(&path).unwrap(), image);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    refused();
    assert!(fs::is_dir(&path));
}

/// Frames of two folders have no one folder to keep a master in, said once: the load is a miss.
#[test]
fn frames_of_two_folders_keep_no_master() {
    let dir = TempDir::new("lens-master-folders");
    let paths = frames_in(&dir, &["one/a.raf", "two/b.raf"]);
    let frames = [paths[0].as_path(), paths[1].as_path()];
    let slot = MasterSlot {
        role: MasterRole::Dark,
        frames: &frames,
        key: lumos_key(&frames),
    };
    let cancel = CancelToken::never();
    let mut cache = MastersFolder::new(&cancel);
    assert!(cache.load(&slot).is_none());
    cache.store(&slot, &dark(0.1));
    let failures = mem::take(cache.failures.get_mut_unpoisoned());
    assert!(
        matches!(
            &*failures,
            [CacheError::SourceDirs { first, other }] if *first == paths[0] && *other == paths[1]
        ),
        "{failures:?}"
    );
}

/// A key as lumos composes one for a dark of `frames`, by building its master through a cache that
/// records it.
fn lumos_key(frames: &[&Path]) -> MasterKey {
    #[derive(Debug, Default)]
    struct Recorder(Mutex<Option<MasterKey>>);
    impl MasterCache for Recorder {
        fn load(&self, slot: &MasterSlot<'_>) -> Option<CfaImage> {
            *self.0.lock_unpoisoned() = Some(slot.key);
            None
        }

        fn store(&self, _: &MasterSlot<'_>, _: &CfaImage) {}
    }
    let recorder = Recorder::default();
    // The frames are not images: the stack fails after the cache was read.
    lumos::CalibrationMasters::build(
        CalibrationSet {
            dark: frames,
            ..CalibrationSet::default()
        },
        &lumos::MastersConfig {
            hot_sigma: SigmaThreshold::DEFAULT,
            cache: Some(&recorder),
        },
        &lumos::IngestConfig::default(),
        lumos::ProgressMonitor::unattended(),
    )
    .unwrap_err();
    recorder.0.lock_unpoisoned().expect("the cache was read")
}

/// Darks at ISO 800 beside a bias at ISO 100 keep their bias, which one warning says; at the bias's
/// own ISO, or with no bias frames, none does. Four frames a role are enough to reject from.
#[test]
fn darks_of_another_setting_than_the_bias_are_told() {
    let dir = TempDir::new("lens-dark-setting");
    let frames = |name: &str, level: f32, iso: u32| -> Vec<PathBuf> {
        (0..4)
            .map(|idx| {
                let mut frame = dark(level);
                frame.metadata.header.iso = Some(iso);
                let path = dir.join(format!("{name}_{iso}_{idx}.fits"));
                frame.write_fits(&path).unwrap();
                path
            })
            .collect()
    };
    let warnings = |bias: Vec<PathBuf>| {
        MastersRequest {
            frames: CalibrationSet {
                dark: frames("dark", 0.125, 800),
                bias,
                ..CalibrationSet::default()
            },
            sigma: SigmaThreshold::new(3.0),
            caching: Caching::Off,
            sensor: SensorChoice::Mono,
            full_scale: FitsFullScale::UNSET,
        }
        .build(&CancelToken::never(), lumos::ProgressCallback::default())
        .unwrap()
        .warnings()
    };
    let told = warnings(frames("bias", 0.0625, 100));
    assert_eq!(told.len(), 1);
    assert!(told[0].starts_with("The darks were taken at another gain, ISO"));
    assert_eq!(warnings(frames("bias", 0.0625, 800)), [""; 0]);
    assert_eq!(warnings(Vec::new()), [""; 0]);
}

/// A missing frame is reported by its stack, cache on or off: lumos keys no master it cannot read
/// the frames of, and the cache is not asked.
#[test]
fn a_missing_frame_fails_the_stack_with_the_cache_on_or_off() {
    let dir = TempDir::new("lens-master-key-cache-off");
    let missing = dir.join("missing.raf");
    let build = |caching| {
        MastersRequest {
            frames: CalibrationSet {
                dark: vec![missing.clone()],
                ..CalibrationSet::default()
            },
            sigma: SigmaThreshold::new(3.0),
            caching,
            sensor: SensorChoice::Auto,
            full_scale: FitsFullScale::UNSET,
        }
        .build(&CancelToken::never(), lumos::ProgressCallback::default())
        .unwrap_err()
    };
    for caching in [Caching::MastersFolder, Caching::Off] {
        assert!(matches!(build(caching), MasterBuildError::Stack(_)));
    }
}
