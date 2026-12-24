//! [`Publish`]: a document's definition written into the library file that holds it.
//!
//! - **The write merges into the file as it is now, and refuses a definition the person was not
//!   asked about**: the file is read again, and a copy there that is not the one the scan listed
//!   writes nothing. As git refuses a push whose expected ref moved
//!   ([`--force-with-lease`](https://git-scm.com/docs/git-push#Documentation/git-push.txt---force-with-leaserefnameexpect)).
//!   Refused: the scan's copy of the file, which undoes each change the scan has not seen.
//! - **Each definition is read against what its own file saw**: the file's against its manifest,
//!   the document's not at all, as this library already reconciled it. Refused: the file's
//!   manifest for both, by which an input the author cleared takes its default again.
//! - **The file's instances of a definition go through an interface edit**, as an update takes a
//!   document's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use scenarium::{
    ChangeSide, Compound, CompoundDigest, CompoundId, CompoundRef, Graph, Library,
    PlacementRejection, RefusedFate,
};
use thiserror::Error;

use crate::core::document::Document;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::load_report::LoadReport;
use crate::core::document::sync_state::Synced;
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::io::document::saved_paths::SavedPaths;
use crate::core::io::document::{self, Loaded, Replace, SaveReport};

/// A publish of `document`'s compound `id` into the library file at `path`, over the definition of
/// digest `expected`, the one the person was asked about.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Publish<'a> {
    pub(crate) path: &'a Path,
    pub(crate) expected: CompoundDigest,
    pub(crate) document: &'a Document,
    pub(crate) id: CompoundId,
}

#[derive(Debug)]
pub(crate) struct Published {
    /// Each compound written, `id` and what it places, with the digest the next scan reads for it.
    pub(crate) digests: BTreeMap<CompoundId, CompoundDigest>,
    pub(crate) report: SaveReport,
}

/// Why a publish wrote nothing.
#[derive(Debug, Error)]
pub(crate) enum PublishError {
    /// The file no longer holds the definition the person was asked about, or changed while the
    /// publish ran.
    #[error(
        "the library file {path} changed since it was read; look at it again",
        path = .path.display()
    )]
    Moved { path: PathBuf },
    #[error("the library file cannot hold it")]
    Placement(#[from] PlacementRejection),
    #[error(transparent)]
    Load(#[from] DocumentLoadError),
    #[error(transparent)]
    Save(DocumentSaveError),
}

impl From<DocumentSaveError> for PublishError {
    fn from(error: DocumentSaveError) -> Self {
        match error {
            DocumentSaveError::ChangedOnDisk { path } => Self::Moved { path },
            error => Self::Save(error),
        }
    }
}

/// Reads the library file again, merges in the compound and each one it places, and writes the
/// file whole.
pub(crate) fn publish(publish: Publish<'_>, library: &Library) -> Result<Published, PublishError> {
    let Publish {
        path,
        expected,
        document,
        id,
    } = publish;
    let loaded = document::load(path)?;
    let graphs = &loaded.document.graphs;
    if graphs.compound(id).is_none() || graphs.digest(id) != expected {
        return Err(PublishError::Moved {
            path: path.to_path_buf(),
        });
    }
    let replace = loaded.stamp.map_or(Replace::Any, Replace::Unchanged);
    let mut file = merged(loaded, document, id, library)?;

    let mut next = file.clone();
    document::read_back(&mut next, path)?;
    let digests: BTreeMap<CompoundId, CompoundDigest> = document
        .graphs
        .placed_first(id)
        .into_iter()
        .map(|placed| (placed, next.graphs.digest(placed)))
        .collect();
    for (&placed, &library) in &digests {
        let local = file.graphs.digest(placed);
        let side = file.sides.get_mut(&placed).expect("the merge gave it one");
        side.synced = Some(Synced { library, local });
    }
    let report = document::save(&file, library, path, SavedPaths::Relative, replace)?;
    Ok(Published { digests, report })
}

/// `file` with `document`'s compound `id` and each one it places in place of the definitions it
/// holds under their ids, or beside them, `id` marked shared. `document` is reconciled against
/// `library`.
fn merged(
    file: Loaded,
    document: &Document,
    id: CompoundId,
    library: &Library,
) -> Result<Document, PlacementRejection> {
    let Loaded {
        document: mut file,
        manifest,
        ..
    } = file;
    log_repairs(&file.reconcile(library, &manifest));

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
        let held = file.sides.get(&placed);
        let side = CompoundSide {
            through: None,
            synced: None,
            shared: placed == id || held.is_some_and(|held| held.shared),
            // The file is what a copy follows, whatever the author's copy does.
            follows: held.is_some_and(|held| held.follows),
            ..document.sides[&placed].clone()
        };
        file.sides.insert(placed, side);
    }
    // Every port is as this library has it, so none counts as gained and each ghost keeps its name.
    let manifest = file.graphs.manifest(library);
    log_repairs(&file.reconcile(library, &manifest));
    Ok(file)
}

fn definition(document: &Document, id: CompoundId) -> CompoundRef<'_> {
    document
        .graphs
        .compound(id)
        .expect("a placed compound is held")
}

fn log_repairs(report: &LoadReport) {
    for repair in &report.repairs {
        tracing::info!(target: "darkroom::library", "publishing: {repair}");
    }
}
