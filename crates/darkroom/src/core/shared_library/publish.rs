//! [`Publish`]: a document's definition written into the library file that holds it.
//!
//! - **The write merges into the file as it is now, and refuses a definition the person was not
//!   asked about**: the file is read again, and where it holds the compound, or one it places, in
//!   another form than the scan read, nothing is written. As git refuses a push whose expected ref
//!   moved
//!   ([`--force-with-lease`](https://git-scm.com/docs/git-push#Documentation/git-push.txt---force-with-leaserefnameexpect)).
//!   Refused: the scan's copy of the file, which undoes each change the scan has not seen.
//! - **A publish writes each compound the published one places, and the question names every one
//!   whose changes in the library it overwrites** ([`overwritten`]): the library holds what the
//!   author saw work. Refused: keeping the library's newer copy of one the author left alone, as
//!   Simulink propagates only the links with changes
//!   ([`propagateHierarchy`](https://www.mathworks.com/help/simulink/ug/control-linked-block-status-programmatically.html)),
//!   which publishes a definition nobody ran and can turn its wires into ghosts; no publish until
//!   each is updated, which leaves no way to overwrite on purpose.
//! - **Each definition is read against what its own file saw**: the file's against its manifest,
//!   the document's not at all, as this library already reconciled it. Refused: the file's
//!   manifest for both, by which an input the author cleared takes its default again.
//! - **A share is with the copy the library lists** ([`SharedLibrary::is_shared_through`]): a compound
//!   another file lists keeps its last share when one around it is published into this file.
//!   Refused: a share recorded of each one written, by which the author's own change to it reads as
//!   an update, and taking the update undoes the change.
//! - **A definition two files hold alike is not published over one of them**: the error names both.
//!   Refused: writing the first, after which the two differ and no copy syncs with either; writing
//!   both, which can fail between them.
//! - **The file's instances of a definition go through an interface edit**, as an update takes a
//!   document's.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use scenarium::{
    ChangeSide, Compound, CompoundDigest, CompoundId, CompoundRef, Graph, GraphSet, Library,
    PlacementRejection, RefusedFate,
};
use thiserror::Error;

use crate::core::document::Document;
use crate::core::document::compound_side::{CompoundSide, SideMarks};
use crate::core::document::reconciled::Reconciled;
use crate::core::document::sync_state::{DefinitionDigest, SyncState, Synced};
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::io::document::saved_paths::SavedPaths;
use crate::core::io::document::{self, LoadedFile, Replace, SaveReport, SaveTarget};
use crate::core::shared_library::{Listing, SharedLibrary};

/// A publish of `document`'s compound `compound` into the library file `shared` lists for it, over the
/// definitions of that file as the scan read it, which the person was asked about.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Publish<'a> {
    pub(crate) shared: &'a SharedLibrary,
    pub(crate) compound: CompoundId,
    pub(crate) document: &'a Document,
    /// What the path of `document`'s own file resolves to.
    pub(crate) open: Option<&'a Path>,
}

#[derive(Debug)]
pub(crate) struct Published {
    /// The digest the next scan reads for each compound written, the published one and what it
    /// places, that the document's copy now shares with the file: one another file lists is synced
    /// with that one, so writing it here is no share of it.
    pub(crate) digests: BTreeMap<CompoundId, DefinitionDigest>,
    pub(crate) report: SaveReport,
    /// How many repairs made the file one this library holds, which the write keeps.
    pub(crate) repairs: usize,
}

/// Why a publish wrote nothing.
#[derive(Debug, Error)]
pub(crate) enum PublishError {
    #[error(transparent)]
    Unlisted(#[from] Unlisted),
    /// The file no longer holds the definitions the person was asked about, or changed while the
    /// publish ran.
    #[error(
        "the library file {path} changed since it was read; look at it again",
        path = .path.display()
    )]
    Moved { path: PathBuf },
    /// A definition the write changes is in several files, which would then differ, and the library
    /// list none a copy can sync with.
    #[error("{name:?} is in several library files, {}; keep it in one", Listed(.paths))]
    HeldTwice { name: String, paths: Vec<PathBuf> },
    #[error("the library file cannot hold it")]
    Placement(#[from] PlacementRejection),
    #[error(transparent)]
    Load(#[from] DocumentLoadError),
    #[error(transparent)]
    Save(DocumentSaveError),
}

/// Why the library lists no one file to publish a compound into: each other case of a [`Listing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum Unlisted {
    #[error("the library lists no definition of this compound")]
    Absent,
    #[error("the library's file is this one, which a save writes")]
    OpenFile,
    #[error("the library lists several versions of this compound")]
    Several,
    #[error("the library is being read again; publish once it has been")]
    Outdated,
}

/// The paths with commas between.
struct Listed<'a>(&'a [PathBuf]);

impl fmt::Display for Listed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (idx, path) in self.0.iter().enumerate() {
            let comma = if idx > 0 { ", " } else { "" };
            write!(f, "{comma}{}", path.display())?;
        }
        Ok(())
    }
}

impl From<DocumentSaveError> for PublishError {
    fn from(error: DocumentSaveError) -> Self {
        match error {
            DocumentSaveError::ChangedOnDisk { path } => Self::Moved { path },
            error => Self::Save(error),
        }
    }
}

/// The names in `scanned`, a library file's graphs as the scan read them, of the compounds whose changes there
/// a publish of `document`'s compound `id` overwrites: `id` first, then those it places. One
/// that is there as the last share of `id` saw it, or moved only by a compound it places, is not
/// named.
pub(crate) fn overwritten(document: &Document, id: CompoundId, scanned: &GraphSet) -> Vec<String> {
    let mut placed = document.graphs.placed_first(id);
    placed.reverse();
    let shared = document.sides[&id].marks.synced.as_ref();
    placed
        .into_iter()
        .filter_map(|placed| {
            let name = &scanned.compound(placed)?.decl.name;
            let seen = shared.and_then(|synced| synced.library.own.get(&placed));
            let unseen = seen != Some(&scanned.own_digest(placed));
            let changed = SyncState::of(document, placed, scanned).changed_there();
            (unseen && changed).then(|| name.clone())
        })
        .collect()
}

/// Reads the library file again, merges in the compound and each one it places, and writes the
/// file whole.
pub(crate) fn publish(publish: Publish<'_>, library: &Library) -> Result<Published, PublishError> {
    let Publish {
        shared,
        compound: id,
        document,
        open,
    } = publish;
    let entry = match shared.listing(id, open) {
        Listing::One(entry) => entry,
        Listing::Absent => return Err(Unlisted::Absent.into()),
        Listing::OpenFile => return Err(Unlisted::OpenFile.into()),
        Listing::Several => return Err(Unlisted::Several.into()),
        Listing::Outdated => return Err(Unlisted::Outdated.into()),
    };
    let (path, scanned) = (shared.path(entry), shared.graphs(entry));
    let loaded = document::load(path)?;
    let moved = document
        .graphs
        .placed_first(id)
        .into_iter()
        .any(|placed| held(&loaded.document.document.graphs, placed) != held(scanned, placed));
    if moved {
        return Err(PublishError::Moved {
            path: path.to_path_buf(),
        });
    }
    let target = SaveTarget {
        path,
        format: loaded.format,
        paths: SavedPaths::Relative,
        replace: loaded.stamp.map_or(Replace::Any, Replace::Unchanged),
    };
    let Merged { mut file, repairs } = merged(loaded, document, id, library)?;

    let mut next = file.clone();
    document::read_back(&mut next, path, target.format)?;
    let mut digests: BTreeMap<CompoundId, DefinitionDigest> = document
        .graphs
        .placed_first(id)
        .into_iter()
        .map(|placed| (placed, DefinitionDigest::of(&next.graphs, placed)))
        .collect();
    for (&placed, digest) in &digests {
        if let Some(split) = shared.split_by(placed, path, digest.whole) {
            return Err(PublishError::HeldTwice {
                name: split.name.clone(),
                paths: shared.paths(split).map(Path::to_path_buf).collect(),
            });
        }
    }
    digests.retain(|&placed, _| shared.is_shared_through(placed, path));
    for (&placed, library) in &digests {
        let library = library.clone();
        let local = DefinitionDigest::of(&file.graphs, placed);
        let side = file.sides.get_mut(&placed).expect("the merge gave it one");
        side.marks.synced = Some(Synced { library, local });
    }
    let report = document::save(&file, library, target)?;
    Ok(Published {
        digests,
        report,
        repairs,
    })
}

/// A library file with a definition merged in, and the repairs made to it.
#[derive(Debug)]
struct Merged {
    file: Document,
    repairs: usize,
}

/// `file` with `document`'s compound `id` and each one it places in place of the definitions it
/// holds under their ids, or beside them, `id` marked shared. `document` is reconciled against
/// `library`.
fn merged(
    file: LoadedFile,
    document: &Document,
    id: CompoundId,
    library: &Library,
) -> Result<Merged, PlacementRejection> {
    let LoadedFile {
        document: file,
        manifest,
        ..
    } = file;
    let (mut file, reconciled) = file.reconciled(library, &manifest);
    let mut repairs = log_repairs(&reconciled);

    let placed = document.graphs.placed_first(id);
    let definitions: BTreeMap<CompoundId, &Graph> = placed
        .iter()
        .map(|&placed| (placed, definition(document, placed).graph))
        .collect();
    file.graphs.admit_definitions(definitions)?;
    // The names of the types its ghosts hold, which this library may lack.
    let names = document.graphs.manifest(library);
    file.graphs.learn_type_names(names.types(), library);
    for placed in placed {
        let compound: Compound = definition(document, placed).into();
        if file.graphs.compound(placed).is_some() {
            let interface = compound.decl.interface.clone();
            let change = file
                .graphs
                .plan_interface(placed, interface, library, RefusedFate::Ghost);
            file.graphs.write_interface(&change, ChangeSide::After);
        }
        file.graphs.put_compound(placed, compound);
        let held = file.sides.get(&placed).map(|held| &held.marks);
        let mine = &document.sides[&placed];
        let side = CompoundSide {
            view: mine.view.clone(),
            through: None,
            marks: SideMarks {
                shared: placed == id || held.is_some_and(|held| held.shared),
                synced: None,
                // The file is what a copy follows, whatever the author's copy does.
                follows: held.is_some_and(|held| held.follows),
                locked: mine.marks.locked,
            },
        };
        file.sides.insert(placed, side);
    }
    // Every port is as this library has it, so none counts as gained and each ghost keeps its name.
    let manifest = file.graphs.manifest(library);
    repairs += log_repairs(&file.reconcile(library, &manifest));
    Ok(Merged { file, repairs })
}

/// The digest of compound `id` in `graphs`, or `None` when they hold none.
fn held(graphs: &GraphSet, id: CompoundId) -> Option<CompoundDigest> {
    graphs.compound(id).is_some().then(|| graphs.digest(id))
}

fn definition(document: &Document, id: CompoundId) -> CompoundRef<'_> {
    document
        .graphs
        .compound(id)
        .expect("a placed compound is held")
}

/// Log each repair of `reconciled`, and count them.
fn log_repairs(reconciled: &Reconciled) -> usize {
    for repair in &reconciled.repairs {
        tracing::warn!(target: "darkroom::library", "publishing: {repair}");
    }
    reconciled.repairs.len()
}
