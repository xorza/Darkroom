//! [`Staged`]: the one way a file gets under its digest.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use common::fs::{self, AtomicFile, PublicationMode};

use crate::core::io::document::resources::hashed_copy::{CopyError, HashedCopy, copy_hashed};
use crate::core::io::document::resources::resource_name::ResourceName;

/// A file read once into a temporary of its resources folder and hashed as it came, for the caller
/// to check before it takes a name. Dropped, it leaves nothing.
#[derive(Debug)]
pub(super) struct Staged {
    file: AtomicFile,
    pub(super) copy: HashedCopy,
}

impl Staged {
    pub(super) fn read(source: &mut dyn Read, root: &Path) -> Result<Self, CopyError> {
        fs::create_dir_all(root).map_err(CopyError::Write)?;
        let mut file = AtomicFile::new(root.join("resource"), PublicationMode::Durable)
            .map_err(CopyError::Write)?;
        let copy = copy_hashed(source, &mut file)?;
        Ok(Self { file, copy })
    }

    /// Give it `name`'s place in `root`, read-only. A file already there is success, seen before
    /// the commit or after a failed one, as another process unpacking the same archive leaves: the
    /// name is the digest of the content.
    pub(super) fn commit(self, root: &Path, name: &ResourceName) -> io::Result<PathBuf> {
        let target = name.unpacked_in(root);
        if fs::is_file(&target) {
            return Ok(target);
        }
        let placed = fs::create_dir_all(root.join(name.digest()))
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
    use std::path::Path;

    use common::{TempDir, fs};

    use crate::core::io::document::resources::hashed_copy::CopyError;
    use crate::core::io::document::resources::hashed_copy::internals::FailsAfter;
    use crate::core::io::document::resources::resource_name::ResourceName;
    use crate::core::io::document::resources::staged::Staged;

    /// Two copies of one content, both read before either takes its name, end as one read-only
    /// file, and a source that fails leaves nothing.
    #[test]
    fn two_copies_of_one_content_are_one_file() {
        let dir = TempDir::new("darkroom-staged");
        let root = dir.join("scene.darkroomz-resources");
        let entries = || fs::read_dir(&root).unwrap().count();
        let failed = Staged::read(
            &mut FailsAfter {
                left: 3,
                interrupted: false,
            },
            &root,
        );
        assert!(matches!(failed, Err(CopyError::Read(_))));
        assert_eq!(entries(), 0);

        let staged = [(); 2].map(|()| Staged::read(&mut &b"good"[..], &root).unwrap());
        assert_eq!(entries(), 2, "two temporaries");
        let name = ResourceName::new(&staged[0].copy.digest, Path::new("a.fits"));
        for staged in staged {
            assert_eq!(staged.copy.digest, blake3::hash(b"good"));
            assert_eq!(staged.copy.len, 4);
            let target = staged.commit(&root, &name).unwrap();
            assert_eq!(target, name.unpacked_in(&root));
            assert_eq!(fs::read(&target).unwrap(), b"good");
            assert!(fs::metadata(&target).unwrap().permissions().readonly());
        }
        assert_eq!(entries(), 1, "the digest's folder alone");
    }
}
