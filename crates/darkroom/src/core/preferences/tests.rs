use std::path::{self, Path, PathBuf};
use std::str;

use common::internals::non_unicode_name;
use common::{FileLock, SerdeFormat, TempDir, fs};
use glam::IVec2;
use lens::MlModelPaths;
use palantir::{ColorScheme, ImageFilter, Preference, Size};

use crate::core::preferences::error::{
    PreferencesLoadError, PreferencesParseError, PreferencesReadError, PreferencesSaveError,
    PreferencesSetAsideError,
};
use crate::core::preferences::interface_size::InterfaceSize;
use crate::core::preferences::preferences_store::{
    BACKUP_COUNT_MAX, OpenFailure, PreferencesStore, Saved, backup_name, lock_name,
};
use crate::core::preferences::recent_documents::RecentDocuments;
use crate::core::preferences::{Preferences, ViewerBg, ViewerPreferences, WindowState};
use crate::core::runtime_host::memory_headroom::MemoryHeadroom;
use crate::core::runtime_host::run_mode::RunMode;
use crate::core::status_log::StatusLog;

fn roundtrip(preferences: &Preferences) -> Preferences {
    let bytes = SerdeFormat::Ron
        .serialize(preferences)
        .expect("preferences RON serializes");
    SerdeFormat::Ron
        .deserialize(&bytes)
        .expect("preferences RON round-trips")
}

/// A populated file and the default both read back equal, field for field.
#[test]
fn preferences_roundtrip() {
    let mut recent = RecentDocuments::default();
    recent.note(Path::new("/tmp/graph.darkroom"));
    let populated = Preferences {
        document_path: Some(PathBuf::from("/tmp/graph.darkroom")),
        recent,
        // Every field off its default, so a field the round trip drops fails.
        load_last_document: false,
        confirm_unsaved_changes: false,
        relative_paths: false,
        interface_size: InterfaceSize::OFFERED[4],
        color_scheme: Preference::Fixed(ColorScheme::Light),
        run_mode: RunMode::Manual,
        memory_headroom: MemoryHeadroom::Gib(4),
        window: Some(WindowState {
            size: Size::new(1440.0, 900.0),
            maximized: true,
            desktop_pos: Some(IVec2::new(120, -40)),
        }),
        viewer: ViewerPreferences {
            bg: ViewerBg::Checker,
            mag_filter: ImageFilter::Linear,
        },
        // One model set and one unset, so both shapes round-trip.
        ml_models: MlModelPaths {
            denoise: Some(PathBuf::from("/models/d.onnx")),
            star_removal: None,
        },
        library_folder: Some(PathBuf::from("/library")),
    };
    let bytes = SerdeFormat::Ron
        .serialize(&populated)
        .expect("preferences RON serializes");
    let text = str::from_utf8(&bytes).expect("preferences RON is UTF-8");
    assert!(text.contains("mag_filter: linear"));
    assert!(text.contains("memory_headroom: gib(4)"), "{text}");
    assert!(
        text.contains("interface_size: 125"),
        "a size saves as its percent"
    );
    assert!(text.contains("color_scheme: Fixed(Light)"), "{text}");

    for preferences in [populated, Preferences::default()] {
        assert_eq!(roundtrip(&preferences), preferences);
    }
}

/// `#[serde(default)]` fills every absent key, so a hand-trimmed file loads, and a size no rung
/// offers loads as the nearest one. A `window` entry with only a size defaults `maximized` to
/// `false`, and with no `desktop_pos` key the position stays `None`, as on Wayland. A key no field
/// holds is skipped, and the rest of the file loads.
#[test]
fn partial_preferences_fill_defaults() {
    for (text, expected) in [
        (&b"()"[..], Preferences::default()),
        (
            b"(interface_size: 117)",
            Preferences {
                interface_size: InterfaceSize::OFFERED[3],
                ..Preferences::default()
            },
        ),
        (
            b"(color_scheme: System)",
            Preferences {
                color_scheme: Preference::System,
                ..Preferences::default()
            },
        ),
        (
            b"(confirm_unsaved_changes: false)",
            Preferences {
                confirm_unsaved_changes: false,
                ..Preferences::default()
            },
        ),
        (
            b"(window: Some((size: (800, 600.5))))",
            Preferences {
                window: Some(WindowState {
                    size: Size::new(800.0, 600.5),
                    maximized: false,
                    desktop_pos: None,
                }),
                ..Preferences::default()
            },
        ),
        (
            b"(interface_size: 117, retired: 4, \
              window: Some((size: (800, 600.5), retired: Some((120, -40)))))",
            Preferences {
                interface_size: InterfaceSize::OFFERED[3],
                window: Some(WindowState {
                    size: Size::new(800.0, 600.5),
                    maximized: false,
                    desktop_pos: None,
                }),
                ..Preferences::default()
            },
        ),
    ] {
        let preferences: Preferences = SerdeFormat::Ron
            .deserialize(text)
            .expect("partial preferences deserialize");
        assert_eq!(preferences, expected, "{}", String::from_utf8_lossy(text));
    }
    // A file that names no scheme opens dark, as a fresh install does.
    assert_eq!(
        Preferences::default().color_scheme,
        Preference::Fixed(ColorScheme::Dark)
    );
    // A window size palantir cannot open is refused at the load, not at the window.
    for text in [
        b"(window: Some((size: (0, 600))))".as_slice(),
        b"(window: Some((size: (800, inf))))",
        b"(window: Some((maximized: true)))",
    ] {
        let read: Result<Preferences, _> = SerdeFormat::Ron.deserialize(text);
        assert!(read.is_err(), "{}", String::from_utf8_lossy(text));
    }
}

/// A path that is not Unicode is left out of the file, wherever it stands, and the rest is saved.
#[test]
fn a_path_that_is_not_unicode_keeps_no_other_field_from_the_file() {
    let dir = TempDir::new("darkroom-preferences-non-unicode");
    let odd = PathBuf::from(non_unicode_name(0));
    let mut recent = RecentDocuments::default();
    recent.note(&dir.join("a.darkroom"));
    let kept = Preferences {
        recent,
        load_last_document: false,
        ..Preferences::default()
    };
    let mut session = Preferences {
        document_path: Some(odd.clone()),
        ml_models: MlModelPaths {
            denoise: Some(odd.clone()),
            star_removal: Some(odd.clone()),
        },
        library_folder: Some(odd.clone()),
        ..kept.clone()
    };
    session.recent.note(&odd);
    let file = dir.join("darkroom.preferences.ron");
    session.save_to(&file).unwrap();
    assert_eq!(Preferences::load_from(&file).unwrap(), kept);
}

/// A change to each choice, a field or a part of one.
fn edits() -> [fn(&mut Preferences); 14] {
    [
        |p| p.document_path = Some(PathBuf::from("a.darkroom")),
        |p| p.load_last_document = !p.load_last_document,
        |p| p.confirm_unsaved_changes = !p.confirm_unsaved_changes,
        |p| p.relative_paths = !p.relative_paths,
        |p| {
            p.interface_size = *InterfaceSize::OFFERED
                .iter()
                .find(|size| **size != p.interface_size)
                .expect("more than one size is offered");
        },
        |p| p.color_scheme = Preference::System,
        |p| p.viewer.bg = ViewerBg::Black,
        |p| p.viewer.mag_filter = ImageFilter::Linear,
        |p| p.ml_models.denoise = Some(PathBuf::from("b.onnx")),
        |p| p.ml_models.star_removal = Some(PathBuf::from("s.onnx")),
        |p| p.recent.note(Path::new("c.darkroom")),
        |p| p.run_mode = RunMode::Manual,
        |p| p.memory_headroom = MemoryHeadroom::Gib(3),
        |p| p.library_folder = Some(PathBuf::from("lib")),
    ]
}

/// Each field but the window's is a choice: a change to it reads as different, and a merge takes it
/// from the side that made it, this session or the file. A change to the window alone reads as the
/// same.
#[test]
fn every_field_but_the_window_is_a_choice() {
    let base = Preferences::default();
    assert!(base.same_choices(&base.clone()));
    for (idx, edit) in edits().into_iter().enumerate() {
        let mut edited = base.clone();
        edit(&mut edited);
        assert!(!edited.same_choices(&base), "edit {idx}");
        let session = Preferences::merged(&base, &base, &edited);
        assert_eq!(session, edited, "edit {idx} of the session");
        let file = Preferences::merged(&edited, &base, &base);
        assert_eq!(file, edited, "edit {idx} of the file");
    }
    let mut resized = base.clone();
    resized.window = Some(WindowState {
        size: Size::new(640.0, 480.0),
        maximized: false,
        desktop_pos: None,
    });
    assert!(resized.same_choices(&base), "the window is no choice");
}

/// The default reopens the last document and asks before it discards changes,
/// remembers no window, and shows the theme backdrop with nearest sampling.
#[test]
fn default_preferences() {
    let defaults = Preferences::default();
    assert_eq!(defaults.document_path, None);
    assert!(defaults.load_last_document);
    assert!(defaults.confirm_unsaved_changes);
    assert_eq!(defaults.window, None);
    assert_eq!(defaults.viewer.bg, ViewerBg::Theme);
    assert_eq!(defaults.viewer.mag_filter, ImageFilter::Nearest);
    assert_eq!(
        defaults.ml_models,
        MlModelPaths {
            denoise: None,
            star_removal: None,
        },
        "no model is set until a person picks one"
    );
    assert!(
        defaults.relative_paths,
        "paths inside the folder save relative"
    );
}

/// A missing file is a first run and reads as the defaults; an unreadable or unparsable one is an
/// error naming it, so the caller can report it rather than overwrite it.
#[test]
fn only_a_missing_file_reads_as_the_defaults() {
    let dir = TempDir::new("darkroom-preferences-load");
    let path = dir.join("darkroom.preferences.ron");

    assert_eq!(
        Preferences::load_from(&path).unwrap(),
        Preferences::default()
    );

    fs::write(&path, b"(confirm_unsaved_changes: false)").unwrap();
    assert_eq!(
        Preferences::load_from(&path).unwrap(),
        Preferences {
            confirm_unsaved_changes: false,
            ..Preferences::default()
        }
    );

    // A relative path a person wrote is the file's folder's; an empty one stays unset.
    let hand_written = br#"(
        document_path: Some("a.darkroom"),
        recent: ["b.darkroom", "sub/c.darkroom"],
        library_folder: Some("lib"),
        ml_models: (denoise: Some("d.onnx"), star_removal: Some("")),
    )"#;
    fs::write(&path, hand_written).unwrap();
    assert_eq!(
        Preferences::load_from(&path).unwrap(),
        Preferences {
            document_path: Some(dir.join("a.darkroom")),
            recent: [dir.join("b.darkroom"), dir.join("sub/c.darkroom")]
                .into_iter()
                .collect(),
            library_folder: Some(dir.join("lib")),
            ml_models: MlModelPaths {
                denoise: Some(dir.join("d.onnx")),
                star_removal: Some(PathBuf::new()),
            },
            ..Preferences::default()
        }
    );

    fs::write(&path, b"(confirm_unsaved_changes: maybe)").unwrap();
    assert!(matches!(
        Preferences::load_from(&path),
        Err(PreferencesLoadError::Parse(PreferencesParseError { path: failed, .. })) if failed == path
    ));

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(matches!(
        Preferences::load_from(&path),
        Err(PreferencesLoadError::Read(PreferencesReadError { path: failed, .. })) if failed == path
    ));
}

/// A file that does not parse moves to the first free backup name beside it, and the session
/// starts on the defaults and keeps saving to the file: the first to `<stem>.invalid.ron`, the next
/// to `<stem>.invalid-2.ron`, each holding the bytes it held. With every backup name taken, or a
/// file that cannot be read, the file stays as it is and the session runs in memory.
#[test]
fn a_file_that_does_not_parse_is_set_aside_and_one_unreadable_is_kept() {
    let dir = TempDir::new("darkroom-preferences-open");
    let path = dir.join("darkroom.preferences.ron");
    assert_eq!(
        backup_name(&path, 1),
        dir.join("darkroom.preferences.invalid.ron")
    );
    assert_eq!(
        backup_name(&path, 2),
        dir.join("darkroom.preferences.invalid-2.ron")
    );
    assert_eq!(
        backup_name(Path::new("prefs"), 3),
        Path::new("prefs.invalid-3")
    );

    for (n, bytes) in [
        (1, b"not ron".as_slice()),
        (2, b"(run_mode: sometimes)".as_slice()),
    ] {
        fs::write(&path, bytes).unwrap();
        let opened = PreferencesStore::File(path.clone()).open();
        assert_eq!(opened.preferences, Preferences::default());
        assert_eq!(opened.store, PreferencesStore::File(path.clone()));
        let backup = backup_name(&path, n);
        assert!(
            matches!(
                opened.failure,
                Some(OpenFailure::SetAside {
                    failure: PreferencesParseError { path: ref failed, .. },
                    backup: ref moved,
                }) if *failed == path && *moved == backup
            ),
            "{:?}",
            opened.failure
        );
        assert_eq!(fs::read(&backup).unwrap(), bytes);
        assert!(!fs::exists(&path), "the file moved");
    }

    for n in 3..=BACKUP_COUNT_MAX {
        fs::write(backup_name(&path, n), b"").unwrap();
    }
    fs::write(&path, b"not ron").unwrap();
    let opened = PreferencesStore::File(path.clone()).open();
    assert_eq!(opened.store, PreferencesStore::Memory);
    assert!(
        matches!(
            opened.failure,
            Some(OpenFailure::Kept {
                failure: PreferencesParseError { .. },
                set_aside: PreferencesSetAsideError::Exhausted { path: ref failed },
            }) if *failed == path
        ),
        "{:?}",
        opened.failure
    );
    assert_eq!(fs::read(&path).unwrap(), b"not ron", "the file stays");
    assert_eq!(
        fs::read(backup_name(&path, 1)).unwrap(),
        b"not ron",
        "no backup is overwritten"
    );

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let opened = PreferencesStore::File(path.clone()).open();
    assert_eq!(opened.store, PreferencesStore::Memory);
    assert!(
        matches!(
            opened.failure,
            Some(OpenFailure::Unreadable(PreferencesReadError { path: ref failed, .. }))
                if *failed == path
        ),
        "{:?}",
        opened.failure
    );
    assert!(fs::is_dir(&path), "the unreadable file stays");
}

/// A save creates the missing configuration directory and writes a file the next load reads back
/// whole; a save that cannot make the directory or write the target names the path that failed.
#[test]
fn a_save_reads_back_and_a_failed_one_names_the_path() {
    let dir = TempDir::new("darkroom-preferences-save");
    let path = dir.join("config").join("darkroom.preferences.ron");
    let saved = Preferences {
        load_last_document: false,
        ..Preferences::default()
    };
    let base = Preferences::default();
    let save = |path: &Path| PreferencesStore::File(path.to_path_buf()).save(&base, &saved);
    assert_eq!(save(&path).unwrap(), Saved::File);
    assert_eq!(Preferences::load_from(&path).unwrap(), saved);

    let blocker = dir.join("not-a-dir");
    fs::write(&blocker, b"").unwrap();
    let under_file = blocker.join("darkroom.preferences.ron");
    assert!(matches!(
        save(&under_file),
        Err(PreferencesSaveError::CreateDir { path: failed, .. }) if failed == blocker
    ));

    let occupied = dir.join("occupied");
    fs::create_dir(&occupied).unwrap();
    assert!(matches!(
        saved.save_to(&occupied),
        Err(PreferencesSaveError::Write { path: failed, .. }) if failed == occupied
    ));
}

/// Two sessions on one file lose nothing of each other: a field one changed stands though the other
/// saves after, and of a field both changed the later save stands. A session that changed nothing
/// writes nothing.
#[test]
fn two_sessions_merge_what_each_changed() {
    let dir = TempDir::new("darkroom-preferences-merge");
    let file = dir.join("darkroom.preferences.ron");
    let store = PreferencesStore::File(file.clone());
    // On Windows a path with no drive is a relative one, which a load joins to the file's folder.
    let rooted = |path: &str| path::absolute(path).unwrap();
    let window = |w| {
        Some(WindowState {
            size: Size::new(w, 480.0),
            maximized: false,
            desktop_pos: None,
        })
    };
    let recent =
        |names: &[&str]| -> RecentDocuments { names.iter().map(|name| dir.join(name)).collect() };
    let base = Preferences {
        recent: recent(&["old", "both"]),
        ..Preferences::default()
    };
    base.save_to(&file).unwrap();

    let b = Preferences {
        recent: recent(&["b", "old", "both"]),
        library_folder: Some(rooted("/library")),
        run_mode: RunMode::Manual,
        viewer: ViewerPreferences {
            bg: ViewerBg::Black,
            ..base.viewer
        },
        ml_models: MlModelPaths {
            denoise: Some(rooted("/b.onnx")),
            star_removal: None,
        },
        window: window(640.0),
        ..base.clone()
    };
    store.save(&base, &b).unwrap();
    // `a` forgot "old", opened a document, and set the other half of what `b` set.
    let a = Preferences {
        recent: recent(&["a", "both"]),
        color_scheme: Preference::System,
        viewer: ViewerPreferences {
            mag_filter: ImageFilter::Linear,
            ..base.viewer
        },
        ml_models: MlModelPaths {
            denoise: None,
            star_removal: Some(rooted("/a.onnx")),
        },
        window: window(800.0),
        ..base.clone()
    };
    store.save(&base, &a).unwrap();
    let merged = Preferences {
        recent: recent(&["a", "b", "both"]),
        library_folder: Some(rooted("/library")),
        color_scheme: Preference::System,
        viewer: ViewerPreferences {
            bg: ViewerBg::Black,
            mag_filter: ImageFilter::Linear,
        },
        ml_models: MlModelPaths {
            denoise: Some(rooted("/b.onnx")),
            star_removal: Some(rooted("/a.onnx")),
        },
        window: window(800.0),
        run_mode: RunMode::Manual,
        ..Preferences::default()
    };
    assert_eq!(Preferences::load_from(&file).unwrap(), merged);

    // Both set the library's folder: the later save stands.
    for folder in ["/one", "/two"] {
        let session = Preferences {
            library_folder: Some(rooted(folder)),
            ..base.clone()
        };
        store.save(&base, &session).unwrap();
        let folder = Some(rooted(folder));
        assert_eq!(
            Preferences::load_from(&file).unwrap().library_folder,
            folder
        );
    }
}

/// A file that does not parse, as a person edits it, keeps its bytes, and so does one another
/// editor holds the lock of; a session with nothing to add leaves a hand-trimmed file as it is.
#[test]
fn a_save_leaves_a_file_it_cannot_merge_with() {
    let dir = TempDir::new("darkroom-preferences-leave");
    let file = dir.join("darkroom.preferences.ron");
    let store = PreferencesStore::File(file.clone());
    let base = Preferences::default();
    let session = Preferences {
        load_last_document: false,
        ..Preferences::default()
    };
    let half = b"(relative_paths: fal".as_slice();
    fs::write(&file, half).unwrap();
    assert!(matches!(
        store.save(&base, &session),
        Err(PreferencesSaveError::Reread(PreferencesLoadError::Parse(_)))
    ));
    assert_eq!(fs::read(&file).unwrap(), half);

    let trimmed = b"(relative_paths: false)".as_slice();
    fs::write(&file, trimmed).unwrap();
    assert_eq!(store.save(&base, &base).unwrap(), Saved::File);
    assert_eq!(fs::read(&file).unwrap(), trimmed, "nothing to add");

    let held = FileLock::try_lock(lock_name(&file)).unwrap().unwrap();
    assert!(matches!(
        store.save(&base, &session),
        Err(PreferencesSaveError::Locked { path }) if path == file
    ));
    assert_eq!(fs::read(&file).unwrap(), trimmed);
    drop(held);
    store.save(&base, &session).unwrap();
    assert_eq!(
        Preferences::load_from(&file).unwrap(),
        Preferences {
            relative_paths: false,
            ..session
        }
    );
}

/// A system that names no configuration folder leaves the session in memory, and says so; one that
/// does has the file there.
#[test]
fn without_a_folder_the_preferences_stay_in_memory() {
    let homeless = PreferencesStore::open_user(None);
    assert_eq!(homeless.store, PreferencesStore::Memory);
    assert_eq!(homeless.preferences, Preferences::default());
    let mut status = StatusLog::default();
    homeless.failure.unwrap().report(&mut status);
    assert_eq!(
        status.cur().unwrap().line,
        "the system names no folder for settings; this session's are not saved"
    );

    let dir = TempDir::new("darkroom-preferences-folder");
    let opened = PreferencesStore::open_user(Some(dir.path()));
    assert!(opened.failure.is_none());
    assert_eq!(
        opened.store,
        PreferencesStore::File(dir.join("darkroom.preferences.ron"))
    );
}
