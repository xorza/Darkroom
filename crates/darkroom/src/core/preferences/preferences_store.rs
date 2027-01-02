//! [`PreferencesStore`]: where a session's preferences persist.
//!
//! - **Two editors merge their preferences by field, under a lock**, as `QSettings` merges an INI
//!   file under an advisory lock ([docs](https://doc.qt.io/qt-6/qsettings.html)): a save takes the
//!   choices its session changed, and the rest from the file as it then lies. Refused: following the
//!   file live, which changes a running editor under a person's hands; the last writer, which drops
//!   the other's choices.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{ErrorChain, FileLock, fs};

use crate::core::preferences::error::{
    PreferencesLoadError, PreferencesParseError, PreferencesReadError, PreferencesSaveError,
    PreferencesSetAsideError,
};
use crate::core::preferences::{PREFERENCES_FILE, Preferences};
use crate::core::status_log::{StatusFamily, StatusLog};

/// The most backups of unparsable preferences files one folder holds; past it the file stays put.
pub(super) const BACKUP_COUNT_MAX: u32 = 100;

/// How long a save waits for another editor's. A save takes a few milliseconds, and the wait holds
/// a frame.
const LOCK_WAIT_MAX: Duration = Duration::from_millis(200);

/// Where a session reads its preferences from and writes changes back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PreferencesStore {
    File(PathBuf),
    /// Nowhere: changes stay in memory. Used when the file could not be read or set aside, and by
    /// driven and harness sessions, which must change nothing on the machine.
    Memory,
}

/// A session's preferences, their store, and why the store's file did not load, if it did not.
#[derive(Debug)]
pub(crate) struct OpenedPreferences {
    pub(crate) preferences: Preferences,
    pub(crate) store: PreferencesStore,
    pub(crate) failure: Option<OpenFailure>,
}

/// Why a session opened on the defaults instead of its file's preferences.
#[derive(Debug)]
pub(crate) enum OpenFailure {
    /// The file did not parse and now lies at `backup`, so the session saves to the file again,
    /// as Firefox keeps a `prefs.js` that does not parse as `Invalidprefs.js`. Refused: staying in
    /// memory, which drops every change until the file is mended by hand.
    SetAside {
        failure: PreferencesParseError,
        backup: PathBuf,
    },
    /// The file did not parse and could not be set aside, so the session runs on
    /// [`PreferencesStore::Memory`].
    Kept {
        failure: PreferencesParseError,
        set_aside: PreferencesSetAsideError,
    },
    /// The file could not be read, so the session runs on [`PreferencesStore::Memory`].
    Unreadable(PreferencesReadError),
    /// The system names no configuration folder, so the session runs on
    /// [`PreferencesStore::Memory`].
    NoFolder,
}

impl OpenFailure {
    /// Say in a note what failed, and what became of the file.
    pub(crate) fn report(&self, status: &mut StatusLog) {
        const FAMILY: StatusFamily = StatusFamily::Preferences;
        match self {
            Self::SetAside { failure, backup } => status.warn(
                FAMILY,
                format!(
                    "{}; kept it as '{}' and started on the defaults",
                    ErrorChain::new(failure),
                    backup.display()
                ),
            ),
            Self::Kept { failure, set_aside } => status.error(
                FAMILY,
                format!(
                    "{}; {}; this session's settings are not saved",
                    ErrorChain::new(failure),
                    ErrorChain::new(set_aside)
                ),
            ),
            Self::Unreadable(failure) => status.error(
                FAMILY,
                format!(
                    "{}; this session's settings are not saved",
                    ErrorChain::new(failure)
                ),
            ),
            Self::NoFolder => status.error(
                FAMILY,
                "the system names no folder for settings; this session's are not saved".to_owned(),
            ),
        }
    }
}

/// Where a [`PreferencesStore::save`] put the preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Saved {
    File,
    /// Nowhere: a memory store keeps them in the session alone.
    Memory,
}

impl PreferencesStore {
    /// The person's preferences, of the file in `folder`, the system's for the editor's
    /// configuration. Refused: the working directory where there is none, which is another one at
    /// each launch.
    pub(crate) fn open_user(folder: Option<&Path>) -> OpenedPreferences {
        folder.map_or_else(
            || OpenedPreferences {
                preferences: Preferences::default(),
                store: Self::Memory,
                failure: Some(OpenFailure::NoFolder),
            },
            |folder| Self::File(folder.join(PREFERENCES_FILE)).open(),
        )
    }

    /// A missing file reads as the defaults. A file that does not parse is set aside
    /// ([`set_aside`]); one that cannot be read or set aside stays as it is, on
    /// [`Self::Memory`].
    pub(crate) fn open(self) -> OpenedPreferences {
        let Self::File(path) = &self else {
            return OpenedPreferences {
                preferences: Preferences::default(),
                store: self,
                failure: None,
            };
        };
        let failure = match Preferences::load_from(path) {
            Ok(preferences) => {
                return OpenedPreferences {
                    preferences,
                    store: self,
                    failure: None,
                };
            }
            Err(PreferencesLoadError::Read(failure)) => OpenFailure::Unreadable(failure),
            Err(PreferencesLoadError::Parse(failure)) => match set_aside(path) {
                Ok(backup) => OpenFailure::SetAside { failure, backup },
                Err(set_aside) => OpenFailure::Kept { failure, set_aside },
            },
        };
        let store = match failure {
            OpenFailure::SetAside { .. } => self,
            OpenFailure::Kept { .. } | OpenFailure::Unreadable(_) | OpenFailure::NoFolder => {
                Self::Memory
            }
        };
        OpenedPreferences {
            preferences: Preferences::default(),
            store,
            failure: Some(failure),
        }
    }

    /// Put what `session` changed since `base`, the preferences this session last loaded or saved,
    /// into the file, and leave the rest as the file has it by now. A missing file takes the session
    /// whole; one that does not read is left alone, as a person may be editing it.
    pub(crate) fn save(
        &self,
        base: &Preferences,
        session: &Preferences,
    ) -> Result<Saved, PreferencesSaveError> {
        let Self::File(path) = self else {
            return Ok(Saved::Memory);
        };
        // A first run has no configuration directory, and both the lock and the file's temporary
        // copy lie in it.
        let folder = path.parent().expect("the file lies in a folder");
        fs::create_dir_all(folder).map_err(|source| PreferencesSaveError::CreateDir {
            path: folder.to_path_buf(),
            source,
        })?;
        let _writing = match FileLock::lock_within(lock_name(path), LOCK_WAIT_MAX) {
            Ok(Some(lock)) => lock,
            Ok(None) => return Err(PreferencesSaveError::Locked { path: path.clone() }),
            Err(source) => {
                return Err(PreferencesSaveError::Lock {
                    path: path.clone(),
                    source,
                });
            }
        };
        match Preferences::read(path)? {
            Some(on_disk) => {
                let merged = Preferences::merged(&on_disk, base, session);
                if merged != on_disk {
                    merged.save_to(path)?;
                }
            }
            None => session.save_to(path)?,
        }
        Ok(Saved::File)
    }
}

/// The file whose lock guards the one at `path`: its own, as each write replaces the preferences
/// file and a lock stays with the file it was taken on.
pub(super) fn lock_name(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.file_name().unwrap_or_default());
    name.push(".lock");
    path.with_file_name(name)
}

/// Move the file at `path` to the first free `<stem>.invalid.<ext>`, then
/// `<stem>.invalid-2.<ext>` up to [`BACKUP_COUNT_MAX`]. Each name is first created empty and
/// exclusively, so no two sessions take one; the move then replaces it. One fixed name is refused:
/// Firefox's single `Invalidprefs.js` stopped every later backup once it existed
/// ([bug 495735](https://bugzilla.mozilla.org/show_bug.cgi?id=495735)).
fn set_aside(path: &Path) -> Result<PathBuf, PreferencesSetAsideError> {
    for n in 1..=BACKUP_COUNT_MAX {
        let backup = backup_name(path, n);
        match fs::create_new(&backup) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(PreferencesSetAsideError::Move {
                    path: backup,
                    source,
                });
            }
        }
        return match fs::rename(path, &backup) {
            Ok(()) => Ok(backup),
            Err(source) => {
                // Best effort: an empty reservation left behind only takes one name.
                fs::remove_file(&backup).ok();
                Err(PreferencesSetAsideError::Move {
                    path: backup,
                    source,
                })
            }
        };
    }
    Err(PreferencesSetAsideError::Exhausted {
        path: path.to_path_buf(),
    })
}

/// The `n`th backup name of `path`, from 1.
pub(super) fn backup_name(path: &Path, n: u32) -> PathBuf {
    assert!(n >= 1, "backup names count from 1");
    let mut name = OsString::from(path.file_stem().unwrap_or_default());
    name.push(".invalid");
    if n > 1 {
        name.push(format!("-{n}"));
    }
    if let Some(ext) = path.extension() {
        name.push(".");
        name.push(ext);
    }
    path.with_file_name(name)
}
