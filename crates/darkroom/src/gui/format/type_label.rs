//! [`TypeLabel`]: a port's type as a tooltip and the inspector name it.

use std::fmt;
use std::fmt::{Display, Formatter};

use scenarium::{DataType, FileKind, FileMode, GraphSet, Library};

/// Human-readable type of a port: the set's name for it ([`GraphSet::type_name`]), and for a file
/// how the port takes it and the extensions its dialog lists, as `Image · file (png, tif)`.
/// Rendered on demand, so a per-frame label builds no `String`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TypeLabel<'a> {
    pub(crate) graphs: &'a GraphSet,
    pub(crate) library: &'a Library,
    pub(crate) data_type: DataType,
}

impl Display for TypeLabel<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.graphs.type_name(self.library, self.data_type))?;
        let DataType::File { kind, mode } = self.data_type else {
            return Ok(());
        };
        f.write_str(match mode {
            FileMode::Open => " \u{b7} file",
            FileMode::OpenMany => " \u{b7} files",
            FileMode::Save => " \u{b7} save path",
        })?;
        let extensions = self
            .library
            .file_kind(kind)
            .map_or(&[][..], FileKind::extensions);
        // Written one at a time, not `join`ed, which would build the intermediate string.
        if let Some((first, rest)) = extensions.split_first() {
            write!(f, " ({first}")?;
            for extension in rest {
                write!(f, ", {extension}")?;
            }
            f.write_str(")")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{DataType, FileKind, FileKindId, FileMode, GraphSet, Library};

    use crate::gui::format::type_label::TypeLabel;

    /// A file names its kind, how the port takes it and the extensions, the separator only
    /// *between* them; a kind with none, or one the library does not register, lists none.
    /// Everything else reads as the library names it, so a tooltip and a palette entry can't
    /// disagree.
    #[test]
    fn a_file_reads_by_its_kind_and_any_other_type_as_the_library_names_it() {
        let [image, any, unknown] = [1, 2, 3].map(FileKindId::from_u128);
        let mut library = Library::default();
        library.add_file_kind(image, FileKind::new("Image", ["fit", "fits", "raf"]));
        library.add_file_kind(any, FileKind::new("File", Vec::<&str>::new()));
        let graphs = GraphSet::default();
        let label = |data_type| {
            TypeLabel {
                graphs: &graphs,
                library: &library,
                data_type,
            }
            .to_string()
        };
        let file = |kind, mode| DataType::File { kind, mode };
        assert_eq!(label(DataType::Any), "Any");
        assert_eq!(label(DataType::Float), "Float");
        assert_eq!(label(DataType::Dir), "Directory");
        assert_eq!(
            label(file(image, FileMode::OpenMany)),
            "Image · files (fit, fits, raf)"
        );
        assert_eq!(label(file(any, FileMode::Open)), "File · file");
        assert_eq!(
            label(file(unknown, FileMode::Save)),
            "Unknown Type · save path"
        );
    }
}
