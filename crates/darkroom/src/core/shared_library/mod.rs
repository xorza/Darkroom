//! [`SharedLibrary`]: the compounds the library folder shares, as one scan read them.
//!
//! - **A library file is an ordinary document**, and each compound it marks shared is listed; its
//!   main graph is where the author wires the compound to sample inputs. As Blender's asset
//!   library, a folder of blend-files whose data is marked an asset. Refused: a format of its
//!   own, with no place for the wiring that shows a compound working.
//! - **A library file is read as it is written**, with no library to reconcile it against off
//!   the frame: a compound with no side is shared by none, and what a place copies in is
//!   reconciled as it enters ([`bring_in`](crate::core::edit::bring_in)).
//! - **A scan reads the folder whole, off the frame**, once at start and when the folder changes,
//!   and keeps it in memory, so a place or an update does no disk read. A file that does not load
//!   is listed with its error; an id two files hold is one entry when their digests are equal and
//!   one per definition when not, which no copy syncs with ([`Listing`]).
//! - **A library file open in the editor is not compared with itself**: the scan holds the version
//!   on disk, so each unsaved edit would read as a change against the library, and a publish would
//!   write the file under the document. Refused: the scan's copy replaced by the open document,
//!   which offers other windows' followers what is not saved.
//! - **A document keeps a copy of each library compound it uses**, and of those that one places,
//!   under the same ids, so it opens anywhere. As Blender's Append, "the asset and all its
//!   dependencies will be Appended (copied) into the current file" ([asset
//!   browser](https://docs.blender.org/manual/en/latest/editors/asset_browser.html)), and Houdini's
//!   definitions saved in the scene. Refused: a link, as Nuke's gizmo, where a script stores "only
//!   the gizmo's name and control settings": the document then needs the library beside it, and a
//!   result changes with a file it does not hold.
//! - **A shared file holds no code**: its compounds are graphs over the built-in funcs, and a
//!   func the receiver lacks comes in as a ghost node, as in any document.
//! - **Update from Library is an undoable edit; Publish to Library asks first.** An Update keeps
//!   each instance's bindings, which name ports by id; a Publish replaces the definition inside
//!   the library file, leaves its main graph, and writes the file whole or not at all. As
//!   Simulink's Restore Link and Push Link ([disable or break
//!   links](https://www.mathworks.com/help/simulink/ug/disable-links-to-library-blocks.html)) and
//!   Houdini's Match Current Definition and Save Node Type.
//! - **A copy tells an update from an edit of its own** by the digests of its last share
//!   ([`SyncState`]).

pub(crate) mod publish;
pub(crate) mod scanner;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{FolderWatchError, fs};
use scenarium::{CompoundDigest, CompoundId, GraphSet, Manifest};
use thiserror::Error;

use crate::core::document::Document;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::read_document::ReadDocument;
use crate::core::document::sync_state::SyncState;
use crate::core::edit::bring_in::Carried;
use crate::core::edit::compound_intent::Update;
use crate::core::io::document;
use crate::core::io::document::document_format::DocumentFormat;
use crate::core::io::document::error::DocumentLoadError;
use crate::core::io::document::resources::RefusedEntry;

#[derive(Debug, Default)]
pub(crate) struct SharedLibrary {
    /// Whether a folder is set to read it from.
    has_folder: bool,
    /// Which scan read it: none for the empty library, then one more per scan that lands, so a
    /// cached value knows when it is stale.
    generation: u64,
    /// This process wrote a file of the folder since, or found one changed: the scan that replaces
    /// this is on its way, and nothing is compared with it until then.
    outdated: bool,
    files: Vec<LibraryFile>,
    entries: Vec<LibraryEntry>,
    problems: Vec<ScanProblem>,
}

/// One file of the folder that loaded, its graphs as it holds them: only what a copy takes from it
/// is made consistent with this editor's library, where it is brought in.
#[derive(Debug)]
struct LibraryFile {
    path: PathBuf,
    /// `path` with its links resolved, which the open document's file compares with.
    canonical: PathBuf,
    graphs: GraphSet,
    /// One per compound at most.
    sides: BTreeMap<CompoundId, CompoundSide>,
    manifest: Manifest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LibraryEntry {
    pub(crate) id: CompoundId,
    pub(crate) name: String,
    pub(crate) digest: CompoundDigest,
    /// Each file that holds it, in name order; never empty.
    files: Vec<usize>,
}

/// What the library has under one id, as a document's copy meets it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Listing<'a> {
    Absent,
    /// The open document is the library file that lists it.
    OpenFile,
    /// The one definition a copy syncs with.
    One(&'a LibraryEntry),
    /// Definitions that differ, in several files.
    Several,
    /// A scan that replaces this one is on its way.
    Outdated,
}

/// What a scan could not take in.
#[derive(Debug, Error)]
pub(crate) enum ScanProblem {
    /// The library file at `path` did not load.
    #[error("the library file {path} did not load", path = .path.display())]
    File {
        path: PathBuf,
        #[source]
        error: DocumentLoadError,
    },
    /// The library file at `path` loaded, without a file it bundles.
    #[error("the library file {path} bundles a file that was not unpacked", path = .path.display())]
    Resource {
        path: PathBuf,
        #[source]
        refused: RefusedEntry,
    },
    /// Later changes of the folder are not seen.
    #[error("the library folder is not watched: its files are read at launch alone")]
    Unwatched(#[source] FolderWatchError),
}

/// What the status line says of `problems`: files that did not load, resources that were not
/// unpacked, then a folder that is not watched; `None` with none.
pub(crate) fn problems_line(problems: &[ScanProblem]) -> Option<String> {
    let mut files = Vec::new();
    let mut resources = 0;
    let mut unwatched = None;
    for problem in problems {
        match problem {
            ScanProblem::File { path, .. } => files.push(path),
            ScanProblem::Resource { .. } => resources += 1,
            ScanProblem::Unwatched(_) => unwatched = Some(problem.to_string()),
        }
    }
    let mut parts = Vec::new();
    match files.as_slice() {
        [] => {}
        [only] => parts.push(format!("the library file {} did not load", only.display())),
        many => parts.push(format!("{} library files did not load", many.len())),
    }
    if resources > 0 {
        parts.push(format!(
            "{resources} bundled file(s) of the library were not unpacked"
        ));
    }
    parts.extend(unwatched);
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Read every `.darkroom` and `.darkroomz` file of `folder` in name order, and list the compounds
/// each marks shared. A folder that cannot be read lists nothing and names itself as the failure,
/// as does an entry of it that does not list. A hidden file is no one's library: macOS writes one,
/// `._a`, beside each file `a` of a share that holds no attributes.
pub(crate) fn scan(folder: &Path) -> SharedLibrary {
    let mut library = SharedLibrary {
        has_folder: true,
        ..SharedLibrary::default()
    };
    let unlisted = |source| ScanProblem::File {
        path: folder.to_path_buf(),
        error: DocumentLoadError::Open {
            path: folder.to_path_buf(),
            source,
        },
    };
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => {
            library.problems.push(unlisted(error));
            return library;
        }
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) if entry.file_name().as_encoded_bytes().starts_with(b".") => {}
            Ok(entry) => paths.push(entry.path()),
            Err(error) => library.problems.push(unlisted(error)),
        }
    }
    paths.retain(|path| DocumentFormat::of_path(path).is_some());
    paths.sort_unstable();
    for path in paths {
        match document::load(&path) {
            Ok(loaded) => {
                let refused = loaded.refused.into_iter();
                library
                    .problems
                    .extend(refused.map(|refused| ScanProblem::Resource {
                        path: path.clone(),
                        refused,
                    }));
                library.add_file(path, loaded.document, loaded.manifest);
            }
            Err(error) => library.problems.push(ScanProblem::File { path, error }),
        }
    }
    library
}

impl SharedLibrary {
    /// Take in what the file at `path` holds, listing each compound it shares that no entry lists
    /// with the same id and digest.
    fn add_file(&mut self, path: PathBuf, held: ReadDocument, manifest: Manifest) {
        let Document { graphs, sides, .. } = held.document;
        let file = self.files.len();
        for (id, compound) in graphs.compounds() {
            if !sides.get(&id).is_some_and(|side| side.marks.shared) {
                continue;
            }
            let digest = graphs.digest(id);
            let listed = self
                .entries
                .iter_mut()
                .find(|entry| entry.id == id && entry.digest == digest);
            match listed {
                Some(entry) => entry.files.push(file),
                None => self.entries.push(LibraryEntry {
                    id,
                    name: compound.decl.name.clone(),
                    digest,
                    files: vec![file],
                }),
            }
        }
        self.files.push(LibraryFile {
            canonical: fs::resolved(&path),
            path,
            graphs,
            sides,
            manifest,
        });
    }

    pub(crate) const fn has_folder(&self) -> bool {
        self.has_folder
    }

    pub(crate) const fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn entries(&self) -> &[LibraryEntry] {
        &self.entries
    }

    pub(crate) fn problems(&self) -> &[ScanProblem] {
        &self.problems
    }

    /// What a copy under `id` meets, in the document whose file resolves to `open`.
    pub(crate) fn listing(&self, id: CompoundId, open: Option<&Path>) -> Listing<'_> {
        if self.outdated {
            return Listing::Outdated;
        }
        let is_open = |entry: &LibraryEntry| {
            let mut files = entry.files.iter().map(|&file| &self.files[file]);
            files.any(|file| Some(&*file.canonical) == open)
        };
        let mut listing = Listing::Absent;
        for entry in self.entries_of(id) {
            if is_open(entry) {
                return Listing::OpenFile;
            }
            listing = match listing {
                Listing::Absent => Listing::One(entry),
                _ => Listing::Several,
            };
        }
        listing
    }

    fn entries_of(&self, id: CompoundId) -> impl Iterator<Item = &LibraryEntry> {
        self.entries.iter().filter(move |entry| entry.id == id)
    }

    /// Whether a copy of compound `id` syncs with the file at `path` once that holds it: the file
    /// lists it, or none does.
    fn is_shared_through(&self, id: CompoundId, path: &Path) -> bool {
        let mut entries = self.entries_of(id).peekable();
        entries.peek().is_none() || entries.any(|entry| self.paths(entry).any(|held| held == path))
    }

    /// The entry of compound `id` that the file at `path` holds beside others, which writing the
    /// definition of digest `written` there would part from them.
    fn split_by(
        &self,
        id: CompoundId,
        path: &Path,
        written: CompoundDigest,
    ) -> Option<&LibraryEntry> {
        self.entries_of(id).find(|entry| {
            entry.digest != written
                && entry.files.len() > 1
                && self.paths(entry).any(|held| held == path)
        })
    }

    /// Each file that holds `entry`, in name order.
    fn paths(&self, entry: &LibraryEntry) -> impl Iterator<Item = &Path> {
        entry.files.iter().map(|&file| &*self.files[file].path)
    }

    /// The first file that holds `entry`, which its definition is read from.
    fn file(&self, entry: &LibraryEntry) -> &LibraryFile {
        &self.files[entry.files[0]]
    }

    pub(crate) fn path(&self, entry: &LibraryEntry) -> &Path {
        &self.file(entry).path
    }

    /// The graphs of the file that holds `entry`, its definition and those it places among them.
    pub(crate) fn graphs(&self, entry: &LibraryEntry) -> &GraphSet {
        &self.file(entry).graphs
    }

    /// The manifest of the file that holds `entry`, which a place and an update read its
    /// definitions against.
    pub(crate) fn manifest(&self, entry: &LibraryEntry) -> &Manifest {
        &self.file(entry).manifest
    }

    /// The update of each compound of `document` that follows the library and whose library copy
    /// moved while it stayed as it last synced: what a scan brings a follower. Each comes after those
    /// it places, so it finds them updated and brings in no second copy.
    /// `open` is where the document's file resolves to.
    pub(crate) fn follower_updates(&self, document: &Document, open: Option<&Path>) -> Vec<Update> {
        let follows = |id: &CompoundId| document.sides[id].marks.follows;
        let mut followers = Vec::new();
        for &id in document.sides.keys().filter(|&id| follows(id)) {
            for placed in document.graphs.placed_first(id) {
                if follows(&placed) && !followers.contains(&placed) {
                    followers.push(placed);
                }
            }
        }
        followers
            .into_iter()
            .filter_map(|id| {
                let Listing::One(entry) = self.listing(id, open) else {
                    return None;
                };
                let state = SyncState::of(document, id, self.graphs(entry));
                (state == SyncState::UpdateAvailable).then(|| self.update(entry))
            })
            .collect()
    }

    /// The update that brings a copy to `entry`'s definition.
    pub(crate) fn update(&self, entry: &LibraryEntry) -> Update {
        Update {
            id: entry.id,
            carried: self.carried(entry),
            manifest: self.manifest(entry).clone(),
        }
    }

    /// `entry`'s definition with each it places, those first.
    pub(crate) fn carried(&self, entry: &LibraryEntry) -> Vec<Carried> {
        let LibraryFile { graphs, sides, .. } = self.file(entry);
        graphs
            .placed_first(entry.id)
            .into_iter()
            .map(|id| Carried::of(graphs, sides, id))
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use scenarium::CompoundId;

    use crate::core::shared_library::{LibraryEntry, Listing, SharedLibrary};

    impl SharedLibrary {
        /// The one entry a copy in a document with no file syncs with.
        pub(crate) fn entry(&self, id: CompoundId) -> Option<&LibraryEntry> {
            match self.listing(id, None) {
                Listing::One(entry) => Some(entry),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests;
