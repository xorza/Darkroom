//! [`PathPreview`]: what a chosen path reads, on a node's pick button and in the inspector.

use std::borrow::Cow;
use std::fmt;
use std::fmt::{Display, Formatter};
use std::path::Path;

/// A path constant where one is chosen: a single path's own file name, or how many files a
/// multi-pick holds. Rendered on demand: the label goes straight into the record pass's text arena.
#[derive(Debug)]
pub(crate) enum PathPreview<'a> {
    Name(Cow<'a, str>),
    /// How many non-empty paths a multi-pick holds, never zero.
    Count(usize),
}

impl<'a> PathPreview<'a> {
    /// `None` for an empty path, which chooses nothing.
    pub(crate) fn single(path: &'a str) -> Option<Self> {
        (!path.is_empty()).then(|| {
            Self::Name(
                Path::new(path)
                    .file_name()
                    .map_or(Cow::Borrowed(path), |name| name.to_string_lossy()),
            )
        })
    }

    /// The label for a multi-path literal: a count, since no one file name stands for the
    /// selection; `None` where none is chosen.
    pub(crate) fn multi(paths: &[String]) -> Option<Self> {
        match paths.iter().filter(|path| !path.is_empty()).count() {
            0 => None,
            count => Some(Self::Count(count)),
        }
    }
}

impl Display for PathPreview<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(name) => f.write_str(name),
            Self::Count(1) => f.write_str("1 file"),
            Self::Count(count) => write!(f, "{count} files"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use crate::gui::format::path_preview::PathPreview;

    #[test]
    fn a_path_reads_its_file_name_and_several_their_count() {
        let single = |path| PathPreview::single(path).map(|preview| preview.to_string());
        let multi = |paths: &[String]| PathPreview::multi(paths).map(|preview| preview.to_string());

        assert_eq!(single(""), None);
        assert_eq!(single("frames/light-01.raf").unwrap(), "light-01.raf");
        // The name is a slice of the path it came from, not a rebuild, which keeps a per-frame
        // label off the heap.
        assert!(matches!(
            PathPreview::single("frames/light-01.raf"),
            Some(PathPreview::Name(Cow::Borrowed("light-01.raf")))
        ));

        assert_eq!(multi(&[]), None);
        assert_eq!(multi(&[String::new()]), None);
        assert_eq!(
            multi(&["frames/light-01.raf".to_string()]).unwrap(),
            "1 file"
        );
        assert_eq!(
            multi(&["a.raf".to_string(), "b.raf".to_string()]).unwrap(),
            "2 files"
        );
    }
}
