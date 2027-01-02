//! [`PathType`]: a port type that names a path, as its pick button and dialog take it.

use scenarium::{DataType, FileKind, FileKindId, FileMode, Library};

/// A port type that names a path: a directory, or a file of a registered kind taken as its mode
/// says. What the pick button reads and which dialog it opens, parsed once off a [`DataType`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathType {
    Dir,
    File { kind: FileKindId, mode: FileMode },
}

impl PathType {
    pub(crate) const fn of(data_type: DataType) -> Option<Self> {
        match data_type {
            DataType::Dir => Some(Self::Dir),
            DataType::File { kind, mode } => Some(Self::File { kind, mode }),
            DataType::Any
            | DataType::Float
            | DataType::Int
            | DataType::Bool
            | DataType::String
            | DataType::Custom(_)
            | DataType::Enum(_) => None,
        }
    }

    pub(crate) const fn prompt(self) -> &'static str {
        match self {
            Self::Dir => "Choose directory…",
            Self::File {
                mode: FileMode::Open,
                ..
            } => "Choose file…",
            Self::File {
                mode: FileMode::OpenMany,
                ..
            } => "Choose files…",
            Self::File {
                mode: FileMode::Save,
                ..
            } => "Choose save path…",
        }
    }

    /// The extensions a dialog filters by: the file kind's, or none, which lists every file, for
    /// a directory and for a kind `library` does not register.
    pub(crate) fn extensions(self, library: &Library) -> &[String] {
        match self {
            Self::Dir => &[],
            Self::File { kind, .. } => library.file_kind(kind).map_or(&[], FileKind::extensions),
        }
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{DataType, FileKind, FileKindId, FileMode, Library};

    use crate::gui::path_type::PathType;

    /// Only a directory and a file name a path; each reads its own prompt.
    #[test]
    fn a_path_type_is_a_directory_or_a_file_and_prompts_for_its_mode() {
        let kind = FileKindId::from_u128(1);
        let file = |mode| DataType::File { kind, mode };
        assert_eq!(PathType::of(DataType::String), None);
        assert_eq!(PathType::of(DataType::Any), None);
        for (data_type, prompt) in [
            (DataType::Dir, "Choose directory…"),
            (file(FileMode::Open), "Choose file…"),
            (file(FileMode::OpenMany), "Choose files…"),
            (file(FileMode::Save), "Choose save path…"),
        ] {
            assert_eq!(
                PathType::of(data_type).unwrap().prompt(),
                prompt,
                "{data_type:?}"
            );
        }
    }

    /// A dialog lists a registered kind's extensions, and none, which is every file, for a
    /// directory and for a kind the library does not register.
    #[test]
    fn a_dialog_filters_by_the_registered_kinds_extensions() {
        let [image, unknown] = [1, 2].map(FileKindId::from_u128);
        let mut library = Library::default();
        library.add_file_kind(image, FileKind::new("Image", ["png", "tif"]));
        let open = |kind| PathType::File {
            kind,
            mode: FileMode::Open,
        };
        assert_eq!(open(image).extensions(&library), ["png", "tif"]);
        assert!(open(unknown).extensions(&library).is_empty());
        assert!(PathType::Dir.extensions(&library).is_empty());
    }
}
