//! Pack Resources: each file a document reads copied into its resources folder. [`sources`] and
//! [`repointed`] read the document on the frame, and [`copy_all`] touches the files off it.
//!
//! - **Pack Resources copies each file the document reads into its resources folder** and points
//!   the paths there, as one edit. The folder is the one an archive unpacks into, so a plain
//!   document reads the copies beside it and a save as an archive bundles them. As Blender's Pack
//!   Resources ([packed data](https://docs.blender.org/manual/en/4.2/files/blend/packed_data.html)),
//!   less its "packing will happen on the next save": here the copy is the pack.
//! - **A file is read once**: streamed into a temporary file in the folder while it is hashed,
//!   then renamed to the name its digest gives, or dropped where a copy of it is there.
//! - **Only a file an input reads is packed**: not a folder, not a path an input writes, and not
//!   what a ghost holds, as no declaration says it names a file to read. A file past
//!   [`MAX_RESOURCE_BYTES`], which no unpack would take, stays where it is, and so does one a
//!   followed or locked compound reads, which takes no edit.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::slice;

use common::{CancelToken, fs};
use scenarium::{
    Binding, ConstValue, DataType, FileMode, Graph, GraphId, InputPort, Library, Scope,
};
use thiserror::Error;

use crate::core::document::Document;
use crate::core::io::document::file_job::JobProgress;
use crate::core::io::document::resources::MAX_RESOURCE_BYTES;
use crate::core::io::document::resources::hashed_copy::CopyError;
use crate::core::io::document::resources::resource_name::ResourceName;
use crate::core::io::document::resources::staged::Staged;

/// One input whose constant Pack Resources points at the copies, and what it holds then.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PackedInput {
    pub(crate) graph: GraphId,
    pub(crate) port: InputPort,
    pub(crate) value: ConstValue,
}

/// Why a pack stopped.
#[derive(Debug, Error)]
pub(crate) enum PackError {
    #[error("the pack was cancelled")]
    Cancelled,
    #[error("could not read {path}", path = .path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("could not write into {path}", path = .path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// The path of each file a pack copied, and of its copy.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Copies(BTreeMap<String, String>);

/// The path of each file `document`'s inputs read, less those that name a copy in `root`, its
/// resources folder. One in another document's resources folder is among them, as that document's
/// folder is a person's to delete.
pub(crate) fn sources(document: &Document, library: &Library, root: &Path) -> BTreeSet<String> {
    let is_packed = |path: &Path| {
        ResourceName::of_unpacked(path).is_some_and(|name| name.unpacked_in(root) == path)
    };
    reading_inputs(document, library)
        .into_iter()
        .flat_map(|(_, _, value)| value.as_fs_paths().into_iter().flatten())
        .filter(|path| !is_packed(Path::new(path)))
        .cloned()
        .collect()
}

/// Copy each of `sources` into `root` under `<digest>/<file name>`. One that is not a file there to
/// read, or is past the size an unpack takes, is left as it is.
pub(crate) fn copy_all(
    sources: &BTreeSet<String>,
    root: &Path,
    progress: &JobProgress,
) -> Result<Copies, PackError> {
    progress.begin(sources.len());
    let mut copies = Copies::default();
    for source in sources {
        let path = Path::new(source);
        if is_packable(path)
            && let Some(copy) = copy_in(path, root, &progress.cancel)?
        {
            copies.0.insert(source.clone(), copy);
        }
        progress.advance();
    }
    Ok(copies)
}

/// The inputs of `document`, as it stands now, whose constants name a file `copies` holds, each
/// with the constant that names the copy.
pub(crate) fn repointed(
    document: &Document,
    library: &Library,
    copies: &Copies,
) -> Vec<PackedInput> {
    let mut packed = Vec::new();
    for (graph, port, value) in reading_inputs(document, library) {
        let mut moved = value.clone();
        let paths: &mut [String] = match &mut moved {
            ConstValue::FsPath(path) => slice::from_mut(path),
            ConstValue::FsPaths(paths) => paths,
            _ => continue,
        };
        let mut changed = false;
        for path in paths {
            if let Some(copy) = copies.0.get(path.as_str()) {
                path.clone_from(copy);
                changed = true;
            }
        }
        if changed {
            packed.push(PackedInput {
                graph,
                port,
                value: moved,
            });
        }
    }
    packed
}

/// Each live constant of `document` on an input that reads files, in graph order, outside a
/// compound that takes no edit: its paths would be copied and every edit of them refused.
fn reading_inputs<'a>(
    document: &'a Document,
    library: &Library,
) -> Vec<(GraphId, InputPort, &'a ConstValue)> {
    let mut reading = Vec::new();
    for (graph, held) in document.graphs.graphs() {
        if document.read_only(graph).is_some() {
            continue;
        }
        let scope = document.graphs.scope(library, graph);
        for (port, binding) in held.wiring().bindings() {
            let Binding::Const(value) = binding else {
                continue;
            };
            if reads_files(scope, held, port) {
                reading.push((graph, port, value));
            }
        }
    }
    reading
}

/// Whether the input at `port`, which `graph` binds, reads the files its constant names.
fn reads_files(scope: Scope<'_>, graph: &Graph, port: InputPort) -> bool {
    let node = graph
        .find(port.node_id)
        .expect("a bound input's node is in the graph");
    let input = scope
        .decl(node)
        .ports()
        .input(port.port)
        .expect("a bound input is declared");
    matches!(
        input.data_type,
        DataType::File {
            mode: FileMode::Open | FileMode::OpenMany,
            ..
        }
    )
}

fn is_packable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= MAX_RESOURCE_BYTES)
}

/// A file read until `cancel` is set, and an error from then on.
#[derive(Debug)]
struct CancelRead<'a, R> {
    source: R,
    cancel: &'a CancelToken,
}

impl<R: Read> Read for CancelRead<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            // Not `Interrupted`, which every reader tries again.
            return Err(io::Error::other("cancelled"));
        }
        self.source.read(buffer)
    }
}

/// Copy the file at `source` into `root` under `<digest>/<file name>`; the copy's path, or `None`
/// for one that grew past [`MAX_RESOURCE_BYTES`] since it was measured, left where it is.
fn copy_in(source: &Path, root: &Path, cancel: &CancelToken) -> Result<Option<String>, PackError> {
    let read = |error| PackError::Read {
        path: source.to_path_buf(),
        source: error,
    };
    let write = |error| PackError::Write {
        path: root.to_path_buf(),
        source: error,
    };
    let mut input = CancelRead {
        source: fs::open(source).map_err(read)?.take(MAX_RESOURCE_BYTES + 1),
        cancel,
    };
    let staged = Staged::read(&mut input, root).map_err(|error| match error {
        CopyError::Read(_) if cancel.is_cancelled() => PackError::Cancelled,
        CopyError::Read(source) => read(source),
        CopyError::Write(source) => write(source),
    })?;
    if staged.copy.len > MAX_RESOURCE_BYTES {
        return Ok(None);
    }
    let name = ResourceName::new(&staged.copy.digest, source);
    let target = staged.commit(root, &name).map_err(write)?;
    target
        .into_os_string()
        .into_string()
        .map(Some)
        .map_err(|_| {
            write(io::Error::new(
                io::ErrorKind::InvalidData,
                "the path is not UTF-8",
            ))
        })
}

#[cfg(test)]
mod tests;
