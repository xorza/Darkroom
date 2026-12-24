//! [`ResourceName`]: the one parser and writer of an entry's name,
//! `resources/<digest>/<file name>`.

use std::fmt::{self, Display, Formatter};
use std::path::{Component, Path, PathBuf};

use blake3::Hash;

use crate::core::io::document::resources::RESOURCES;

const DIGEST_LEN: usize = 64;

/// An entry's name in its full form alone: the digest is 64 lowercase hex digits, as blake3 writes
/// one, and the file name one part of a path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ResourceName(String);

impl ResourceName {
    /// The entry of the content `digest` names, from the file at `source`; one whose name is no
    /// Unicode reads `resource`.
    pub(super) fn new(digest: &Hash, source: &Path) -> Self {
        let file = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| is_file_name(name))
            .unwrap_or("resource");
        Self::of_parts(digest.to_hex().as_str(), file)
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        let (digest, file) = value
            .strip_prefix(RESOURCES)?
            .strip_prefix('/')?
            .split_once('/')?;
        Self::checked(digest, file)
    }

    /// The entry an unpacked file at `path`, `<archive>-resources/<digest>/<file name>`, came from.
    pub(super) fn of_unpacked(path: &Path) -> Option<Self> {
        archive_of(path)?;
        let digest = path.parent()?.file_name()?.to_str()?;
        Self::checked(digest, path.file_name()?.to_str()?)
    }

    fn checked(digest: &str, file: &str) -> Option<Self> {
        let is_digest = digest.len() == DIGEST_LEN
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        (is_digest && is_file_name(file)).then(|| Self::of_parts(digest, file))
    }

    fn of_parts(digest: &str, file: &str) -> Self {
        Self(format!("{RESOURCES}/{digest}/{file}"))
    }

    pub(super) fn unpacked_in(&self, root: &Path) -> PathBuf {
        root.join(self.digest()).join(self.file())
    }

    pub(super) fn digest(&self) -> &str {
        &self.0[RESOURCES.len() + 1..][..DIGEST_LEN]
    }

    pub(crate) fn file(&self) -> &str {
        &self.0[RESOURCES.len() + 1 + DIGEST_LEN + 1..]
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ResourceName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn is_file_name(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(part)) if part == name)
        && components.next().is_none()
}

/// The archive whose resources folder `path`, `<archive>-resources/<digest>/<file name>`, lies in:
/// the inverse of [`folder`](super::folder).
pub(super) fn archive_of(path: &Path) -> Option<PathBuf> {
    let root = path.parent()?.parent()?;
    let archive = root.file_name()?.to_str()?.strip_suffix("-resources")?;
    (!archive.is_empty()).then(|| root.with_file_name(archive))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::core::io::document::resources::folder;
    use crate::core::io::document::resources::resource_name::{ResourceName, archive_of};

    /// The full form alone is a name, and its parts read back; an unpacked file gives its name
    /// and its archive.
    #[test]
    fn a_name_has_one_form_and_gives_its_place_and_its_archive() {
        let digest = blake3::hash(b"pixels").to_hex().to_string();
        let text = format!("resources/{digest}/a.fits");
        let name = ResourceName::parse(&text).unwrap();
        assert_eq!(name.as_str(), text);
        assert_eq!((name.digest(), name.file()), (digest.as_str(), "a.fits"));
        assert_eq!(
            ResourceName::new(&blake3::hash(b"pixels"), Path::new("/p/a.fits")),
            name
        );
        for other in [
            "resources/logo.png".to_owned(),
            "resources/../escape".to_owned(),
            format!("resources/{}/a.fits", digest.to_uppercase()),
            format!("resources/{digest}"),
            format!("resources/{digest}/"),
            format!("resources/{digest}/a/b"),
            format!("resources/{digest}/.."),
            format!("other/{digest}/a.fits"),
            format!("resources/{}/a.fits", &digest[1..]),
        ] {
            assert_eq!(ResourceName::parse(&other), None, "{other}");
        }

        let archive = Path::new("/p/a.darkroomz");
        let unpacked = name.unpacked_in(&folder(archive));
        assert_eq!(
            unpacked,
            Path::new("/p/a.darkroomz-resources")
                .join(&digest)
                .join("a.fits")
        );
        assert_eq!(ResourceName::of_unpacked(&unpacked), Some(name));
        assert_eq!(archive_of(&unpacked).as_deref(), Some(archive));
        let beside = Path::new("/p/resources").join(&digest).join("a.fits");
        assert_eq!(ResourceName::of_unpacked(&beside), None);
    }
}
