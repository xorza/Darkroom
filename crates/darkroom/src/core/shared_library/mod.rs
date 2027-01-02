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

use common::{CancelToken, FolderWatchError, fs};
use scenarium::{CompoundDigest, CompoundId, GraphSet, Manifest};
use thiserror::Error;

use crate::core::document::Document;
use crate::core::document::carried::CarriedSet;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::read_document::ReadDocument;
use crate::core::document::sync_state::{DefinitionDigest, SyncState};
use crate::core::document_file;
use crate::core::document_file::document_format::DocumentFormat;
use crate::core::document_file::error::{DocumentLoadError, LoadCause};
use crate::core::document_file::job_progress::JobProgress;
use crate::core::document_file::resources::RefusedEntry;
use crate::core::edit::compound_intent::{CompoundIntent, Mark, Update};
use crate::core::edit::plan::Plan;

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
    #[error("a library file did not load")]
    File(#[source] DocumentLoadError),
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
            ScanProblem::File(error) => files.push(&error.path),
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

impl SharedLibrary {
    /// Read every `.darkroom` and `.darkroomz` file of `folder` in name order, and list the
    /// compounds each marks shared; `None` once `cancel` is set, which stops between two files and
    /// inside an unpack. A folder that cannot be read lists nothing and names itself as the
    /// failure, as does an entry of it that does not list. A hidden file is no one's library: macOS
    /// writes one, `._a`, beside each file `a` of a share that holds no attributes.
    fn scan(folder: &Path, cancel: &CancelToken) -> Option<Self> {
        let mut library = Self {
            has_folder: true,
            ..Self::default()
        };
        let unlisted = |error| ScanProblem::File(LoadCause::Open(error).at(folder));
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) => {
                library.problems.push(unlisted(error));
                return Some(library);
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
        let progress = JobProgress::stopped_by(cancel.clone());
        for path in paths {
            if cancel.is_cancelled() {
                return None;
            }
            match document_file::decode(&path).and_then(|decoded| decoded.into_loaded(&progress)) {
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
                Err(DocumentLoadError {
                    cause: LoadCause::Cancelled,
                    ..
                }) => return None,
                Err(error) => library.problems.push(ScanProblem::File(error)),
            }
        }
        Some(library)
    }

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

    /// The update of each compound of `document` that follows the library and whose library copy
    /// moved while it stayed as it last synced: what a scan brings a follower. Each comes after those
    /// it places, so it finds them updated and brings in no second copy.
    /// `open` is where the document's file resolves to.
    pub(crate) fn follower_updates(&self, document: &Document, open: Option<&Path>) -> Vec<Update> {
        let follows = |id: &CompoundId| document.sides[id].marks.follows;
        let followers = document.sides.keys().copied().filter(follows);
        document
            .graphs
            .placed_first(followers)
            .into_iter()
            .filter(follows)
            .filter_map(|id| {
                let Listing::One(entry) = self.listing(id, open) else {
                    return None;
                };
                let state = SyncState::of(document, id, self.graphs(entry));
                (state == SyncState::UpdateAvailable).then(|| self.update(entry))
            })
            .collect()
    }

    /// The edit by which compound `id` of `document` follows the library: it comes to the library's
    /// definition with it, as the next scan alone would bring it there, and none may come. `None`
    /// where the library lists no one definition, or the copy has changes of its own to lose.
    pub(crate) fn follow(
        &self,
        document: &Document,
        id: CompoundId,
        open: Option<&Path>,
    ) -> Option<Plan> {
        let Listing::One(entry) = self.listing(id, open) else {
            return None;
        };
        let theirs = self.graphs(entry);
        let mut plan = Plan::default();
        plan.compound(match SyncState::of(document, id, theirs) {
            SyncState::UpdateAvailable => CompoundIntent::Update(Box::new(self.update(entry))),
            // Level by equality alone, as a copy pasted from another document, it would read
            // changed in both at the library's next change.
            SyncState::InSync => CompoundIntent::SetMark {
                id,
                to: Mark::Synced(DefinitionDigest::of(theirs, id)),
            },
            SyncState::ChangedHere | SyncState::ChangedInBoth => return None,
        });
        plan.compound(CompoundIntent::SetMark {
            id,
            to: Mark::Follows(true),
        });
        Some(plan)
    }

    /// The update that brings a copy to `entry`'s definition.
    pub(crate) fn update(&self, entry: &LibraryEntry) -> Update {
        Update {
            id: entry.id,
            carried: self.carried(entry),
        }
    }

    /// `entry`'s definition with each it places, those first.
    pub(crate) fn carried(&self, entry: &LibraryEntry) -> CarriedSet {
        let file = self.file(entry);
        CarriedSet::read(&file.graphs, &file.sides, file.manifest.clone(), [entry.id])
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::path::Path;

    use common::CancelToken;
    use scenarium::CompoundId;

    use crate::core::shared_library::{LibraryEntry, Listing, SharedLibrary};

    /// The library of `folder`, read on this thread.
    pub(crate) fn scan(folder: &Path) -> SharedLibrary {
        SharedLibrary::scan(folder, &CancelToken::never()).expect("nothing cancels it")
    }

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
