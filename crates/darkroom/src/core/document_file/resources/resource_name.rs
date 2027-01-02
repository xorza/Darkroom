//! [`ResourceName`]: the one parser and writer of an entry's name,
//! `resources/<digest>/<file name>`.
//!
//! - **The file name is one every system takes**, checked as text and not by the running system's
//!   rules: none of the reserved characters and device names of
//!   [Naming Files](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file), and no dot
//!   or space at its end. Refused: the source's own name, which another system does not unpack.

use std::fmt::{self, Display, Formatter};
use std::path::{Path, PathBuf};

use blake3::Hash;

use crate::core::document_file::resources::RESOURCES;

const DIGEST_LEN: usize = 64;

/// An entry's name in its full form alone: the digest is 64 lowercase hex digits, as blake3 writes
/// one, and the file name one every system takes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ResourceName(String);

impl ResourceName {
    /// The entry of the content `digest` names, from the file at `source`, under its
    /// [portable name](portable_name); one that is no Unicode reads `resource`.
    pub(super) fn new(digest: &Hash, source: &Path) -> Self {
        let name = source.file_name().and_then(|name| name.to_str());
        let file = portable_name(name.unwrap_or("resource"));
        Self::checked(digest.to_hex().as_str(), &file).expect("a mended name is one")
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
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
        (is_digest && is_portable(file)).then(|| Self(format!("{RESOURCES}/{digest}/{file}")))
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

/// `name` as every system takes a file's: with a `_` in place of what some system refuses, and
/// before a device's. An empty one stays empty.
pub(crate) fn portable_name(name: &str) -> String {
    let mut file: String = name
        .chars()
        .map(|c| if is_reserved(c) { '_' } else { c })
        .collect();
    if file.ends_with(['.', ' ']) {
        file.pop();
        file.push('_');
    }
    if names_device(&file) {
        file.insert(0, '_');
    }
    file
}

/// Whether every system takes `name` as a file's.
fn is_portable(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(is_reserved)
        && !name.ends_with(['.', ' '])
        && !names_device(name)
}

fn is_reserved(c: char) -> bool {
    c < ' ' || "<>:\"/\\|?*".contains(c)
}

/// Whether Windows reads `name` as a device, whatever follows its first dot: `NUL.tar.gz` is `NUL`.
fn names_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let numbered = |port: &str| {
        stem.get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case(port))
            && matches!(
                &stem[3..],
                "1" | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
                    | "\u{b9}"
                    | "\u{b2}"
                    | "\u{b3}"
            )
    };
    ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || numbered("COM")
        || numbered("LPT")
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

    use crate::core::document_file::resources::folder;
    use crate::core::document_file::resources::resource_name::{ResourceName, archive_of};

    /// A file whose name some system refuses is bundled under one each takes, and what `new` writes
    /// reads back; a name every system takes stays as it is.
    #[test]
    fn a_bundled_file_takes_a_name_every_system_takes() {
        let digest = blake3::hash(b"pixels");
        for (source, file) in [
            ("a.fits", "a.fits"),
            ("M31_22:30.fits", "M31_22_30.fits"),
            ("a\\b.fits", "a_b.fits"),
            ("<a>|\"b\"?*\u{1}", "_a___b____"),
            ("CON.fits", "_CON.fits"),
            ("nul", "_nul"),
            ("lpt9.tar.gz", "_lpt9.tar.gz"),
            ("COM\u{b2} .x", "_COM\u{b2} .x"),
            ("COM0", "COM0"),
            ("console.fits", "console.fits"),
            ("a.", "a_"),
            ("a. ", "a._"),
            (".hidden", ".hidden"),
            (
                "\u{440}\u{430}\u{43c}\u{430}.fits",
                "\u{440}\u{430}\u{43c}\u{430}.fits",
            ),
        ] {
            if cfg!(windows) && source.contains(['\\', ':']) {
                // Not a file name there, so no file has it.
                continue;
            }
            let name = ResourceName::new(&digest, &Path::new("/p").join(source));
            assert_eq!(name.file(), file, "{source:?}");
            assert_eq!(ResourceName::parse(name.as_str()), Some(name));
        }
    }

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
            format!("resources/{digest}/M31_22:30.fits"),
            format!("resources/{digest}/a\\b.fits"),
            format!("resources/{digest}/a."),
            format!("resources/{digest}/com1.fits"),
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
