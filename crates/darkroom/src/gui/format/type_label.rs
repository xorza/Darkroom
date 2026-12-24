//! [`TypeLabel`]: a port's type as a tooltip and the inspector name it.

use std::fmt;
use std::fmt::{Display, Formatter};

use scenarium::{DataType, GraphSet, Library};

use crate::gui::path_type::PathType;

/// Human-readable type of a port: a path's kind, mode and extensions ([`PathType::label`]), and the
/// set's name for everything else ([`GraphSet::type_name`]). Rendered on demand, so a per-frame
/// label builds no `String`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TypeLabel<'a> {
    pub(crate) graphs: &'a GraphSet,
    pub(crate) library: &'a Library,
    pub(crate) data_type: DataType,
}

impl Display for TypeLabel<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match PathType::of(self.data_type) {
            Some(path_type) => path_type.label(self.graphs, self.library).fmt(f),
            None => f.write_str(self.graphs.type_name(self.library, self.data_type)),
        }
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{DataType, FileKind, FileKindId, FileMode, GraphSet, Library};

    use crate::gui::format::type_label::TypeLabel;

    /// A path names its kind, mode and extensions, everything else the library's own name for the
    /// type, so a tooltip and a palette entry can't disagree.
    #[test]
    fn a_path_reads_by_its_kind_and_any_other_type_as_the_library_names_it() {
        let image = FileKindId::from_u128(1);
        let mut library = Library::default();
        library.add_file_kind(image, FileKind::new("Image", ["png"]));
        let graphs = GraphSet::default();
        let label = |data_type| {
            TypeLabel {
                graphs: &graphs,
                library: &library,
                data_type,
            }
            .to_string()
        };
        assert_eq!(label(DataType::Any), "Any");
        assert_eq!(label(DataType::Float), "Float");
        assert_eq!(
            label(DataType::File {
                kind: image,
                mode: FileMode::Save,
            }),
            "Image · save path (png)"
        );
    }
}
