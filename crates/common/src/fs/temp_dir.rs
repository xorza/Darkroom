//! [`TempDir`]: a directory of the process's own, removed with what it holds.

use std::fs;
use std::io;
use std::iter;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    /// A fresh empty directory in `parent`. `tag` says what it is for, which [`temp_dir_tag`] reads
    /// back from the name. The drop alone removes it: one a killed process made stays until
    /// something sweeps it.
    ///
    /// # Panics
    ///
    /// When `tag` holds a character outside POSIX's portable file-name characters, `A`–`Z`,
    /// `a`–`z`, `0`–`9`, `.`, `_` and `-`
    /// ([POSIX.1-2017 §3.282](https://pubs.opengroup.org/onlinepubs/9699919799/basedefs/V1_chap03.html#tag_03_282)),
    /// so a tag fails on every system or on none: Windows refuses `:`, `<`, `>`, `"`, `|`, `?` and
    /// `*` in a name where Unix takes them.
    pub fn create_in(parent: &Path, tag: &str) -> io::Result<Self> {
        create_first_free(iter::repeat_with(|| candidate(parent, tag))).map(Self)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best effort: a test that made an entry unremovable on purpose, to watch an eviction
        // fail on it, must not then fail in teardown.
        fs::remove_dir_all(&self.0).ok();
    }
}

/// The process ID separates processes. A shared counter keeps [`TempDir`] and test `TempFile` names
/// distinct within one process.
///
/// # Panics
///
/// When `tag` contains a character [`TempDir::create_in`] refuses.
pub(crate) fn candidate(parent: &Path, tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    assert!(
        tag.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
        "a temp tag holds portable file-name characters alone: {tag:?}"
    );
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    parent.join(format!("darkroom-{tag}-{}-{sequence}", process::id()))
}

/// The tag of a folder [`TempDir`] named `name`: `driver` of `darkroom-driver-6014-0`.
pub fn temp_dir_tag(name: &str) -> Option<&str> {
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let (rest, sequence) = name.strip_prefix("darkroom-")?.rsplit_once('-')?;
    let (tag, process) = rest.rsplit_once('-')?;
    (is_number(sequence) && is_number(process)).then_some(tag)
}

/// Make the first of `candidates` nothing occupies, not even a dangling link: a killed process
/// leaves its directories behind, and a later process can have its id. The make is the test, so
/// two makers cannot both take one name.
fn create_first_free(candidates: impl IntoIterator<Item = PathBuf>) -> io::Result<PathBuf> {
    for candidate in candidates {
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("an endless supply of candidates")
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::fs;
    use std::path::PathBuf;

    use crate::TempDir;
    use crate::internals::temp_root;

    impl TempDir {
        pub fn new(tag: &str) -> Self {
            Self::create_in(temp_root(), tag).expect("a test temp directory is creatable")
        }

        /// The entries directly under it, for a fixture that counts what a store wrote.
        pub fn entry_count(&self) -> usize {
            fs::read_dir(&self.0)
                .expect("a live temp directory lists")
                .flatten()
                .count()
        }

        /// The entries directly under it, in a stable order.
        pub fn entries(&self) -> Vec<PathBuf> {
            let mut entries: Vec<PathBuf> = fs::read_dir(&self.0)
                .expect("a live temp directory lists")
                .flatten()
                .map(|entry| entry.path())
                .collect();
            entries.sort();
            entries
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileSystem, fs as common_fs};

    /// A directory lies in its parent, named for the workspace and its tag, goes with its drop,
    /// and skips every name a file, a directory or a dangling link holds.
    #[test]
    fn a_temp_dir_skips_taken_names_and_goes_with_its_drop() {
        let parent = TempDir::new("parent");
        assert_eq!(
            parent.path().parent().unwrap(),
            FileSystem::disk_temp_dir().unwrap()
        );
        let dir = TempDir::create_in(parent.path(), "probe").unwrap();
        assert_eq!(dir.path().parent().unwrap(), parent.path());
        let name = dir.path().file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("darkroom-probe-"), "{name}");
        assert!(common_fs::is_dir(dir.path()));
        let path = dir.path().to_path_buf();
        drop(dir);
        assert!(!common_fs::exists(&path), "the drop removes it");

        let taken = ["file", "dir", "link"].map(|name| parent.join(name));
        fs::write(&taken[0], b"").unwrap();
        fs::create_dir(&taken[1]).unwrap();
        common_fs::symlink(parent.join("absent"), &taken[2]).unwrap();
        let free = parent.join("free");
        assert_eq!(
            create_first_free(taken.into_iter().chain([free.clone()])).unwrap(),
            free
        );
        assert!(common_fs::is_dir(&free));
    }

    /// The tag of a name is what [`candidate`] was given, whole; a name of another form has none.
    #[test]
    fn a_tag_reads_back_from_the_name() {
        for (name, tag) in [
            ("darkroom-driver-6014-0", Some("driver")),
            ("darkroom-a-b-1-2", Some("a-b")),
            (
                "darkroom-darkroom-driver-quit-12-0",
                Some("darkroom-driver-quit"),
            ),
            ("darkroom-driver-x-0", None),
            ("darkroom-driver-1-", None),
            ("darkroom-1-0", None),
            ("other-driver-1-0", None),
        ] {
            assert_eq!(temp_dir_tag(name), tag, "{name}");
        }
        let made = candidate(Path::new(""), "a-b");
        assert_eq!(temp_dir_tag(made.to_str().unwrap()), Some("a-b"));
    }

    /// A tag in the portable file-name characters names a directory on every system, and one with
    /// a character Windows refuses fails on every system, here as on Windows.
    #[test]
    fn a_tag_takes_portable_file_name_characters_alone() {
        let parent = TempDir::new("portable");
        let dir = TempDir::create_in(parent.path(), "Az09._-").unwrap();
        let name = dir.path().file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("darkroom-Az09._--"), "{name}");
        for tag in ["mode-CacheMode { ram: Auto }", "a:b", "a/b", "a b", "é"] {
            let refused =
                std::panic::catch_unwind(|| TempDir::create_in(parent.path(), tag)).is_err();
            assert!(refused, "{tag:?}");
        }
    }
}
