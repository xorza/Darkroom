//! Test-only helpers, reachable from downstream crates' test targets under the
//! `internals` feature without entering the released surface.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the one route of a test to what `fs` leaves out"
)]

#[expect(
    unsafe_code,
    reason = "a `GlobalAlloc` is an `unsafe` trait; the audit counts allocations"
)]
pub mod alloc_audit;
pub mod alone;
pub mod module_order;
pub(crate) mod temp_file;
pub(crate) mod unreadable;
pub mod with_unknown_field;

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::fs::temp_dir;
use crate::{FileSystem, FolderWatchError, platform};

/// For writing an existing file in place, neither created nor truncated.
pub fn open_write(path: impl AsRef<Path>) -> io::Result<File> {
    OpenOptions::new().write(true).open(path)
}

pub const DEBUG_OUTPUT_VAR: &str = "DARKROOM_TEST_OUTPUT";

/// Where a test or example writes a file for a person to look at: `test_output/<name>` under the
/// workspace root, with its parent directories made.
pub fn output_path(name: &str) -> PathBuf {
    let path = workspace_root().join("test_output").join(name);
    fs::create_dir_all(
        path.parent()
            .expect("an output file has a parent directory"),
    )
    .expect("create an output directory");
    path
}

/// [`output_path`], or `None` when nobody asked: debug output is opt-in through
/// [`DEBUG_OUTPUT_VAR`].
pub fn debug_output_path(name: &str) -> Option<PathBuf> {
    env::var_os(DEBUG_OUTPUT_VAR)?;
    Some(output_path(name))
}

/// Why a system gave no folder watch.
pub fn folder_watch_error() -> FolderWatchError {
    FolderWatchError::Create(notify::Error::generic("a test's"))
}

/// The `idx`-th of 128 file names that are not Unicode, each one unit: a byte on Unix, an
/// unpaired UTF-16 surrogate on Windows. A file system may refuse one — APFS refuses a name that
/// is not UTF-8.
pub fn non_unicode_name(idx: u8) -> OsString {
    platform::internals::non_unicode_name(idx)
}

/// Make a socket at `path`, which is neither a file nor a folder; `false` on Windows, which keeps
/// none in a folder a test can list.
pub fn make_socket(path: &Path) -> bool {
    platform::internals::make_socket(path)
}

/// Count all process threads by name, including those started by libraries and drivers. Unnamed
/// threads use the empty string. Linux threads inherit the creator's name until they run and set
/// their own.
pub fn running_threads() -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for name in platform::internals::thread_names() {
        *counts.entry(name).or_insert(0) += 1;
    }
    counts
}

/// The publication temporaries beside `destination`, which a failed publication must not leave
/// behind: every file named like the ones [`fs`](crate::fs) writes before it renames.
pub fn publication_temp_files(destination: &Path) -> Vec<PathBuf> {
    let prefix = format!("{}.", destination.file_name().unwrap().to_string_lossy());
    fs::read_dir(destination.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|candidate| {
            candidate
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
                && candidate
                    .extension()
                    .is_some_and(|extension| extension == "tmp")
        })
        .collect()
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("`common` sits in `crates`, under the workspace root")
        .to_path_buf()
}

/// Use [`FileSystem::disk_temp_dir`] directly. A private root under a shared temp directory can
/// exclude other users. A tmpfs would charge fixtures to RAM and prevent the frame store from
/// spilling.
pub(crate) fn temp_root() -> &'static Path {
    static ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
        FileSystem::disk_temp_dir().expect("a temporary directory on disk: set `TMPDIR` to one")
    });
    &ROOT
}

/// A free path in [`temp_root`] nothing else will pick, named as a [`TempDir`](crate::TempDir)
/// is, from the one counter both share.
fn unique_temp_path(tag: &str) -> PathBuf {
    first_free(iter::repeat_with(|| temp_dir::candidate(temp_root(), tag)))
}

/// The first of `candidates` nothing occupies, not even a dangling link: a killed run leaves its
/// paths behind, and a later process can have its id.
fn first_free(candidates: impl IntoIterator<Item = PathBuf>) -> PathBuf {
    candidates
        .into_iter()
        .find(|candidate| fs::symlink_metadata(candidate).is_err())
        .expect("an endless supply of candidates")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TempDir, fs};

    #[test]
    fn paths_resolve_under_the_workspace_root() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(
            root.join("Cargo.lock").is_file() && root.join("crates/common/Cargo.toml").is_file(),
            "the root holds the lockfile and `crates`"
        );
        let root = root.canonicalize().unwrap();

        let output = output_path("common_internals/probe.txt");
        assert!(output.parent().unwrap().is_dir(), "the parent is made");
        assert_eq!(
            output.parent().unwrap().canonicalize().unwrap(),
            root.join("test_output/common_internals")
        );
        assert_eq!(output.file_name().unwrap(), "probe.txt");
        fs::remove_dir(output.parent().unwrap()).unwrap();
    }

    /// A temp path skips every name a file, a directory or a dangling link holds.
    #[test]
    fn temp_paths_skip_taken_names() {
        let dir = TempDir::new("probe");
        let taken = ["file", "dir", "link"].map(|name| dir.join(name));
        fs::write(&taken[0], b"").unwrap();
        fs::create_dir(&taken[1]).unwrap();
        fs::symlink(dir.join("absent"), &taken[2]).unwrap();
        let free = dir.join("free");
        assert_eq!(first_free(taken.into_iter().chain([free.clone()])), free);
    }
}
