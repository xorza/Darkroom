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
//! - **Only a file an input reads is packed**, by its constant or an interface input's default: not
//!   a folder, not a path an input writes, and not what a ghost holds, as no declaration says it
//!   names a file to read. A file past [`MAX_RESOURCE_BYTES`], which no unpack would take, stays
//!   where it is, and so does one a followed or locked compound reads, which takes no edit.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use common::{CancelToken, fs};
use scenarium::{Binding, CompoundId, ConstValue, GraphId, InputPort, Interface, Library};
use thiserror::Error;

use crate::core::document::Document;
use crate::core::document::path_use::PathUse;
use crate::core::io::document::file_job::JobProgress;
use crate::core::io::document::resources::MAX_RESOURCE_BYTES;
use crate::core::io::document::resources::hashed_copy::CopyError;
use crate::core::io::document::resources::resource_name::ResourceName;
use crate::core::io::document::resources::staged::Staged;

/// One place Pack Resources points at the copies, and what it holds then.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Repointed {
    /// The constant of an input.
    Input {
        graph: GraphId,
        port: InputPort,
        value: ConstValue,
    },
    /// The interface of a compound, with each default that named a file read.
    Interface {
        compound: CompoundId,
        to: Box<Interface>,
    },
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

/// The path of each file `document`'s inputs and its interfaces' defaults read, less those that name
/// a copy in `root`, its resources folder. One in another document's resources folder is among them,
/// as that document's folder is a person's to delete.
pub(crate) fn sources(document: &Document, library: &Library, root: &Path) -> BTreeSet<String> {
    let is_packed = |path: &Path| {
        ResourceName::of_unpacked(path).is_some_and(|name| name.unpacked_in(root) == path)
    };
    reading_inputs(document, library)
        .into_iter()
        .map(|(_, _, value)| value)
        .chain(editable_interfaces(document).flat_map(|(_, interface)| reading_defaults(interface)))
        .flat_map(|value| value.as_fs_paths().into_iter().flatten())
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

/// Each place of `document`, as it stands now, that names a file `copies` holds, with what names
/// the copy: the inputs, then one interface a compound.
pub(crate) fn repointed(document: &Document, library: &Library, copies: &Copies) -> Vec<Repointed> {
    let mut repointed = Vec::new();
    for (graph, port, value) in reading_inputs(document, library) {
        let mut value = value.clone();
        if copies.repoint(&mut value) {
            repointed.push(Repointed::Input { graph, port, value });
        }
    }
    for (compound, interface) in editable_interfaces(document) {
        if reading_defaults(interface).next().is_none() {
            continue;
        }
        let mut to = interface.clone();
        let mut changed = false;
        to.retain_defaults(|data_type, value| {
            if PathUse::of_type(data_type) == Some(PathUse::Reads) {
                changed |= copies.repoint(value);
            }
            true
        });
        if changed {
            let to = Box::new(to);
            repointed.push(Repointed::Interface { compound, to });
        }
    }
    repointed
}

impl Copies {
    /// Point each path of `value` a copy was made of at the copy; whether there was one.
    fn repoint(&self, value: &mut ConstValue) -> bool {
        let mut changed = false;
        for path in value.as_fs_paths_mut().into_iter().flatten() {
            if let Some(copy) = self.0.get(path.as_str()) {
                path.clone_from(copy);
                changed = true;
            }
        }
        changed
    }
}

/// Each interface of `document` a pack may edit: a compound's that takes edits.
fn editable_interfaces(document: &Document) -> impl Iterator<Item = (CompoundId, &Interface)> {
    document
        .graphs
        .compounds()
        .filter(|&(id, _)| document.read_only(GraphId::Compound(id)).is_none())
        .map(|(id, compound)| (id, &compound.decl.interface))
}

/// The defaults of `interface` on inputs that read files.
fn reading_defaults(interface: &Interface) -> impl Iterator<Item = &ConstValue> {
    interface
        .inputs()
        .iter()
        .filter(|input| PathUse::of_type(input.data_type) == Some(PathUse::Reads))
        .filter_map(|input| input.default_value.as_ref())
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
            if PathUse::of_input(scope, held, port) == Some(PathUse::Reads) {
                reading.push((graph, port, value));
            }
        }
    }
    reading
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
