//! [`ImageLoader`]: the func that loads one picture from one file.

use std::cmp::Reverse;
use std::path::Path;

use glam::Vec2;
use scenarium::{
    Binding, ConstValue, DataType, FileKind, FileMode, Func, InputPort, Library, NodeDecl, NodeId,
    PortId, Wiring,
};

use crate::core::edit::graph_intent::GraphIntent;
use crate::core::view_tap;

/// A func that gives an image once its one open input names a file. Found by what it declares, so a
/// library brings its own loaders and none is named here.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageLoader<'a> {
    func: &'a Func,
    /// The input that names the file.
    file: PortId,
    kind: &'a FileKind,
}

impl<'a> ImageLoader<'a> {
    fn all(library: &'a Library) -> impl Iterator<Item = Self> {
        library.iter().filter_map(|func| Self::new(library, func))
    }

    fn new(library: &'a Library, func: &'a Func) -> Option<Self> {
        view_tap::image_output(NodeDecl::Func(func))?;
        let mut open = func
            .inputs()
            .iter()
            .filter(|input| input.required && input.default_value.is_none());
        let (Some(file), None) = (open.next(), open.next()) else {
            return None;
        };
        let DataType::File {
            kind,
            mode: FileMode::Open,
        } = file.data_type
        else {
            return None;
        };
        Some(Self {
            func,
            file: file.id,
            kind: library.file_kind(kind)?,
        })
    }

    /// The extensions of the files a loader of `library` takes, sorted, each once.
    pub(crate) fn extensions(library: &'a Library) -> Vec<&'a str> {
        let mut extensions: Vec<&str> = Self::all(library)
            .flat_map(|loader| loader.kind.extensions())
            .map(String::as_str)
            .collect();
        extensions.sort_unstable();
        extensions.dedup();
        extensions
    }

    /// The loader for the file at `path`: of those that take its extension, the one that takes the
    /// fewest others, as it is made for the file, the first by name among equals.
    pub(crate) fn of(library: &'a Library, path: &Path) -> Option<Self> {
        let extension = path.extension()?;
        Self::all(library)
            .filter(|loader| {
                let mut taken = loader.kind.extensions().iter();
                taken.any(|taken| extension.eq_ignore_ascii_case(taken))
            })
            .max_by_key(|loader| {
                let count = loader.kind.extensions().len();
                (Reverse(count), Reverse(loader.func.name()))
            })
    }

    /// The edits that add the loader as `node_id` at `pos`, its file input holding `file`.
    pub(crate) fn intents(self, node_id: NodeId, pos: Vec2, file: ConstValue) -> [GraphIntent; 2] {
        [
            GraphIntent::AddNode {
                pos,
                node_id,
                node: self.func.into(),
                bindings: Wiring::defaults(node_id, self.func.ports()),
            },
            GraphIntent::SetInput {
                input: InputPort::new(node_id, self.file),
                to: Some(Binding::Const(file)),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use imaginarium::SUPPORTED_EXTENSIONS;
    use scenarium::Library;

    use crate::core::edit::image_loader::ImageLoader;
    use crate::core::runtime_library::RuntimeLibrary;

    /// A raster file gets the loader made for it and a FITS the astronomical one, which takes both;
    /// a file no loader takes gets none. The dialog lists what any takes.
    #[test]
    fn a_file_gets_the_loader_made_for_it() {
        let runtime = RuntimeLibrary::stock();
        let library = runtime.cur();
        let loader = |path: &str| {
            ImageLoader::of(library, Path::new(path)).map(|loader| loader.func.name().to_owned())
        };
        for (path, name) in [
            ("a.png", Some("Load Image")),
            ("a.TIF", Some("Load Image")),
            ("a.fits", Some("Load Astro Image")),
            ("a.darkroom", None),
            ("png", None),
        ] {
            assert_eq!(loader(path).as_deref(), name, "{path}");
        }
        let listed = ImageLoader::extensions(library);
        for extension in SUPPORTED_EXTENSIONS.iter().chain(&["fits"]) {
            let count = listed.iter().filter(|&held| held == extension).count();
            assert_eq!(count, 1, "{extension}");
        }
        assert!(ImageLoader::extensions(&Library::default()).is_empty());
    }
}
