//! [`Staging`]: the one way a file gets under its digest, for an unpack and a pack.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use common::CancelToken;
use common::fs::{self, AtomicFile, PublicationMode};

use crate::core::document_file::resources::hashed_copy::{CopyError, HashedCopy, copy_hashed};
use crate::core::document_file::resources::resource_name::ResourceName;

/// The resources folder one unpack or pack writes into, made with its first file. Taken, it is rid
/// of the temporaries a killed one left, each as large as the file it was of.
#[derive(Debug)]
pub(super) struct Staging<'a> {
    pub(super) root: &'a Path,
}

/// A file read once into a temporary of its resources folder and hashed as it came, for the caller
/// to check before it takes a name. Dropped, it leaves nothing.
#[derive(Debug)]
pub(super) struct Staged<'a> {
    root: &'a Path,
    file: AtomicFile,
    pub(super) copy: HashedCopy,
}

/// A file read until `cancel` is set, and an error from then on.
struct CancelRead<'a> {
    source: &'a mut dyn Read,
    cancel: &'a CancelToken,
}

impl Read for CancelRead<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            // Not `Interrupted`, which every reader tries again.
            return Err(io::Error::other("cancelled"));
        }
        self.source.read(buffer)
    }
}

impl<'a> Staging<'a> {
    pub(super) fn new(root: &'a Path) -> Self {
        fs::sweep_stale_temporaries(root, SystemTime::now());
        Self { root }
    }

    /// Read `source` until it ends. A set `cancel` fails the read, which the caller tells from a
    /// source that failed by the token.
    pub(super) fn read(
        &self,
        source: &mut dyn Read,
        cancel: &CancelToken,
    ) -> Result<Staged<'a>, CopyError> {
        let root = self.root;
        fs::create_dir_all(root).map_err(CopyError::Write)?;
        let mut file = AtomicFile::new(root.join("resource"), PublicationMode::Durable)
            .map_err(CopyError::Write)?;
        let copy = copy_hashed(&mut CancelRead { source, cancel }, &mut file)?;
        Ok(Staged { root, file, copy })
    }
}

impl Staged<'_> {
    /// Give it `name`'s place in the folder, read-only. A file already there is success, seen
    /// before the commit or after a failed one, as another process unpacking the same archive
    /// leaves: the name is the digest of the content.
    pub(super) fn commit(self, name: &ResourceName) -> io::Result<PathBuf> {
        let target = name.unpacked_in(self.root);
        if fs::is_file(&target) {
            return Ok(target);
        }
        let placed = fs::create_dir_all(self.root.join(name.digest()))
            .and_then(|()| self.file.commit_as(&target))
            .and_then(|()| {
                let mut permissions = fs::metadata(&target)?.permissions();
                permissions.set_readonly(true);
                fs::set_permissions(&target, permissions)
            });
        match placed {
            Err(error) if !fs::is_file(&target) => Err(error),
            _ => Ok(target),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use common::{CancelToken, TempDir, fs, internals};

    use crate::core::document_file::resources::hashed_copy::CopyError;
    use crate::core::document_file::resources::hashed_copy::test_internals::FailsAfter;
    use crate::core::document_file::resources::resource_name::ResourceName;
    use crate::core::document_file::resources::staged::Staging;

    /// Gives one byte a read, and sets the token with the third.
    struct CancelledAtThree<'a> {
        given: usize,
        cancel: &'a CancelToken,
    }

    impl Read for CancelledAtThree<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.given += 1;
            if self.given == 3 {
                self.cancel.cancel();
            }
            buffer[0] = b'x';
            Ok(1)
        }
    }

    /// Two copies of one content, both read before either takes its name, end as one read-only
    /// file, and a source that fails or is cancelled halfway leaves nothing.
    #[test]
    fn two_copies_of_one_content_are_one_file() {
        let dir = TempDir::new("darkroom-staged");
        let root = dir.join("scene.darkroomz-resources");
        let entries = || fs::read_dir(&root).unwrap().count();
        let staging = Staging::new(&root);
        let failed = staging.read(
            &mut FailsAfter {
                left: 3,
                interrupted: false,
            },
            &CancelToken::new(),
        );
        assert!(matches!(failed, Err(CopyError::Read(_))));
        assert_eq!(entries(), 0);

        let cancel = CancelToken::new();
        let mut endless = CancelledAtThree {
            given: 0,
            cancel: &cancel,
        };
        let cancelled = staging.read(&mut endless, &cancel);
        assert!(matches!(cancelled, Err(CopyError::Read(_))));
        assert_eq!(endless.given, 3, "the read after the cancel is not made");
        assert_eq!(entries(), 0);

        let cancel = CancelToken::new();
        let staged = [(); 2].map(|()| staging.read(&mut &b"good"[..], &cancel).unwrap());
        assert_eq!(entries(), 2, "two temporaries");
        let name = ResourceName::new(&staged[0].copy.digest, Path::new("a.fits"));
        for staged in staged {
            assert_eq!(staged.copy.digest, blake3::hash(b"good"));
            assert_eq!(staged.copy.len, 4);
            let target = staged.commit(&name).unwrap();
            assert_eq!(target, name.unpacked_in(&root));
            assert_eq!(fs::read(&target).unwrap(), b"good");
            assert!(fs::metadata(&target).unwrap().permissions().readonly());
        }
        assert_eq!(entries(), 1, "the digest's folder alone");
    }

    /// The temporary of a run killed two days ago goes as the folder is next written; one of an
    /// hour ago may be another window's, and stays.
    #[test]
    fn a_folder_taken_to_write_into_loses_what_a_killed_run_left() {
        let dir = TempDir::new("darkroom-staged-sweep");
        let hours_old = [("resource.1.0.tmp", 48), ("resource.1.1.tmp", 1)];
        for (name, hours) in hours_old {
            let path = dir.join(name);
            fs::write(&path, b"half").unwrap();
            internals::open_write(&path)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_hours(hours))
                .unwrap();
        }
        let _staging = Staging::new(dir.path());
        assert_eq!(
            hours_old.map(|(name, _)| fs::exists(dir.join(name))),
            [false, true]
        );
    }
}
