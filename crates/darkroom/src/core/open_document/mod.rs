//! The document currently open in a frontend, with its persistence path and its edit history.
//!
//! Every mutation of the document goes through this type: a frontend hands it intents and it
//! decides what they mean, records them, and lands their outcomes. The history lives here so the
//! two are replaced together when a different file is opened.
//!
//! # Decisions
//!
//! - **What a load changes is reported.** A node, a binding or a subscription the library refuses is
//!   kept as a ghost, what of the view and the layout does not fit is reset, and the document is
//!   dirty, so a save accepts the change. Refused: refusing the document; resetting the port to its
//!   default, which changes the meaning with no warning.
//! - **The report is one status line plus the log.** One warning line counts the changes the load
//!   made and the paths this system cannot read as written, and one `tracing` warning names each;
//!   the next success of the document family, such as a save, clears the line. Refused: a list in
//!   the editor, as new UI to design and build.

pub(crate) mod edit_report;
pub(crate) mod load_report;

use std::mem;
use std::path::{Path, PathBuf};

use common::{ErrorChain, Id, fs};
use scenarium::{GraphId, Library, Manifest};

use crate::core::document::Document;
use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::navigation::Navigation;
use crate::core::document::read_document::ReadDocument;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::document_file::error::DocumentSaveError;
use crate::core::document_file::on_disk::OnDisk;
use crate::core::document_file::saved_paths::SavedPaths;
use crate::core::document_file::{self, Replace, SaveReport, SaveTarget};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::error::IntentError;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::landing::Landing;
use crate::core::edit::step_facts::{Reach, StepFacts};
use crate::core::edit::undo_history::UndoHistory;
use crate::core::open_document::edit_report::EditReport;
use crate::core::open_document::load_report::LoadReport;

/// Byte budget for the undo history's packed entries; the oldest drop on overflow. It holds several
/// picks of thousands of files.
const UNDO_HISTORY_BYTES: usize = 16 << 20;

/// The name of a document never saved.
pub(crate) const UNTITLED: &str = "Untitled";

#[derive(Debug)]
pub(crate) struct OpenDocument {
    /// Told apart from every other document opened, the same file opened again among them.
    id: Id<Self>,
    document: Document,
    /// Its file, once it has one.
    file: Option<OpenFile>,
    /// The content revision its file holds, and an empty document that has none; `None` where no
    /// file holds the document as it is. An undo back to the saved state still reads dirty, the
    /// safe direction. Refused: a place in the undo history, as Qt's [clean
    /// index](https://doc.qt.io/qt-6/qundostack.html), which reads clean there and so changes when
    /// a person is asked.
    saved_revision: Option<u64>,
    /// Moved by every edit, undo or redo that changes saved content, which the recovery copies.
    content_revision: u64,
    /// Moved by every edit, undo or redo that changes what a compound's digest or its last share
    /// reads ([`Reach::Definition`]); caches of a value read off the definitions key on it. A drag
    /// leaves it.
    definition_revision: u64,
    /// This document's undo history; opening another file replaces the pair.
    history: UndoHistory,
    /// What the batch [`Self::commit`] is recording came to, kept so edits allocate no list once
    /// grown. Empty between commits.
    batch: Landing,
}

impl Default for OpenDocument {
    /// An empty document with a fresh history, hand-written as the byte budget has no zero.
    fn default() -> Self {
        Self {
            id: Id::unique(),
            document: Document::default(),
            file: None,
            saved_revision: Some(0),
            content_revision: 0,
            definition_revision: 0,
            history: UndoHistory::new(UNDO_HISTORY_BYTES),
            batch: Landing::default(),
        }
    }
}

impl OpenDocument {
    /// The document File ▸ New and an empty launch open: no graph yet, and beside the main graph's
    /// pane, which keeps the focus, the viewer over the inspector. As Substance Designer's default.
    /// Refused: the viewer above the graph, Fusion's and Nuke's, which halves the graph's height;
    /// the inspector alone, which leaves the image no place.
    pub(crate) fn new_document() -> Self {
        let mut open = Self::default();
        for tab in [
            TabRef::Viewer(ViewTarget::Active),
            TabRef::Inspector(InspectTarget::Selection),
        ] {
            open.document.navigate(Navigation::Show(tab));
        }
        open
    }

    pub(crate) const fn id(&self) -> Id<Self> {
        self.id
    }

    pub(crate) const fn document(&self) -> &Document {
        &self.document
    }

    pub(crate) fn on_disk(&self) -> Option<&OnDisk> {
        self.file.as_ref().map(|file| &file.at)
    }

    /// Where its file resolves to, by which a file of the library is told to be this one.
    pub(crate) fn canonical_path(&self) -> Option<&Path> {
        self.file.as_ref().map(|file| &*file.canonical)
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.on_disk().map(|on_disk| &*on_disk.path)
    }

    /// Whether saved content changed since its file was read or written; navigation leaves it.
    pub(crate) fn is_dirty(&self) -> bool {
        self.saved_revision != Some(self.content_revision)
    }

    pub(crate) fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub(crate) const fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Take everything `requests` holds for this document and apply it, as [`DocumentQueue`] says
    /// when.
    #[must_use]
    pub(crate) fn drain_requests(
        &mut self,
        requests: &mut DocumentQueue,
        library: &Library,
    ) -> EditReport {
        // Usually nothing is queued, and the commit is what allocates.
        if requests.is_empty() {
            return EditReport::default();
        }
        self.commit(requests.drain(), library, EditSource::Pane)
    }

    /// Apply `queued`: a graph edit is built, applied and recorded; a navigation moves the
    /// workspace in place.
    ///
    /// No-op and stale intents are dropped per intent, a refused
    /// [`Plan`](crate::core::edit::plan::Plan) whole, and an empty batch records nothing. A run of
    /// intents becomes one undo entry, and a batch whose every step joins a held gesture folds into
    /// that gesture's entry, so a drag held for N frames is one Ctrl+Z; a cancel takes the
    /// gesture's open entry back whole, then applies where it began as an edit of its own.
    ///
    /// # Panics
    ///
    /// On a [`MalformedIntent`](crate::core::edit::error::MalformedIntent). Widgets read every
    /// identity they emit from the live document, so the worst they build is stale; a malformed
    /// intent is our own bug, and the steps before it would reach no history.
    #[must_use]
    pub(crate) fn commit(
        &mut self,
        queued: impl IntoIterator<Item = DocumentRequest>,
        library: &Library,
        source: EditSource,
    ) -> EditReport {
        debug_assert!(
            self.batch.steps.is_empty(),
            "the last commit left steps behind"
        );
        let mut run = BatchRun::default();
        for item in queued {
            if let Some(graph) = item.graph() {
                // A person clicks what the last frame showed, and an edit ahead of the click may
                // have taken the graph out.
                if !self.document.holds_tab(TabRef::Graph(graph)) {
                    continue;
                }
                if source == EditSource::Pane {
                    self.document.activate(graph);
                }
            }
            match item {
                DocumentRequest::Graph {
                    graph,
                    intent,
                    gesture,
                } => {
                    self.record(&mut run, gesture, |document, landing| {
                        intent.commit(document, graph, library, landing)
                    });
                }
                DocumentRequest::Cancel {
                    gesture,
                    graph,
                    otherwise,
                } => {
                    // The batch so far is its own entry, so the withdraw finds the gesture's entry
                    // as the frames before left it.
                    self.history
                        .push(&mut self.batch.steps, run.gesture.named());
                    run.gesture = BatchGesture::Empty;
                    if let Some(facts) = self.history.withdraw(gesture, &mut self.document) {
                        run.report.facts |= facts;
                    }
                    self.record(&mut run, None, |document, landing| {
                        otherwise.commit(document, graph, library, landing)
                    });
                }
                // It records no step and breaks no run of edits.
                DocumentRequest::Navigate(to) => self.document.navigate(to),
                // An edit of the set of graphs joins the batch's entry, outside any gesture.
                DocumentRequest::Compound(intent) => {
                    self.record(&mut run, None, |document, landing| {
                        intent.commit(document, library, landing)
                    });
                }
                DocumentRequest::Plan { plan, .. } => {
                    self.record(&mut run, None, |document, landing| {
                        plan.commit(document, library, landing)
                    });
                }
            }
        }
        self.history
            .push(&mut self.batch.steps, run.gesture.named());
        run.report.losses = mem::take(&mut self.batch.losses);
        self.land(run.report)
    }

    /// Land one edit of a batch: `edit` applies its steps and keeps them in the batch, and what
    /// they changed folds into `run`, as part of the held `gesture` or of none.
    ///
    /// # Panics
    ///
    /// On a malformed intent; see [`Self::commit`].
    fn record(
        &mut self,
        run: &mut BatchRun,
        gesture: Option<GestureId>,
        edit: impl FnOnce(&mut Document, &mut Landing) -> Result<(), IntentError>,
    ) {
        let committed = self.batch.steps.len();
        let outcome = edit(&mut self.document, &mut self.batch);
        match outcome {
            Ok(()) => {}
            Err(IntentError::Refused(refusal)) => run.report.refused = Some(refusal),
            Err(error @ IntentError::Malformed(_)) => panic!("{}", ErrorChain::new(&error)),
        }
        for step in &self.batch.steps[committed..] {
            run.report.facts |= step.facts();
        }
        if self.batch.steps.len() > committed {
            run.gesture = run.gesture.and(gesture);
        }
    }

    /// Replay the last entry backwards; a no-op with nothing to undo. The graph it changed comes to
    /// the front, which is navigation: it records nothing and does not dirty.
    #[must_use]
    pub(crate) fn undo(&mut self) -> Replay {
        let facts = self.history.undo(&mut self.document);
        self.replayed(facts)
    }

    /// Replay the next entry forwards, the mirror of [`Self::undo`].
    #[must_use]
    pub(crate) fn redo(&mut self) -> Replay {
        let facts = self.history.redo(&mut self.document);
        self.replayed(facts)
    }

    fn replayed(&mut self, facts: Option<StepFacts>) -> Replay {
        let report = self.land(EditReport {
            facts: facts.unwrap_or_default(),
            ..EditReport::default()
        });
        Replay {
            report,
            hidden: self.document.bring_forward(report.facts.touched),
        }
    }

    /// Move the revisions `report` says moved, after a commit, an undo or a redo. A debug build also
    /// checks that the edits left the document valid, so a step that forgets part of what it
    /// changes fails at the edit rather than at the next save.
    #[must_use]
    fn land(&mut self, report: EditReport) -> EditReport {
        debug_assert!(
            self.document.validate().is_ok(),
            "the edits left the document invalid: {:?}",
            self.document.validate()
        );
        let reach = report.facts.reach;
        if reach >= Reach::Layout {
            self.content_revision += 1;
        }
        if reach >= Reach::Definition {
            self.definition_revision += 1;
        }
        report
    }

    /// The content revision; see the field.
    pub(crate) const fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /// The definition revision; see the field.
    pub(crate) const fn definition_revision(&self) -> u64 {
        self.definition_revision
    }

    /// Open what a file held, made consistent with `library` by
    /// [`ReadDocument::reconciled`]. One that changed something leaves the document dirty.
    pub(crate) fn from_loaded(
        loaded: document_file::LoadedFile,
        library: &Library,
    ) -> LoadedDocument {
        let document_file::LoadedFile {
            document,
            manifest,
            refused,
            on_disk,
        } = loaded;
        let (document, reconciled) = document.reconciled(library, &manifest);
        let report = LoadReport {
            reconciled,
            refused_entries: refused,
        };
        let open = Self {
            document,
            file: Some(OpenFile::new(on_disk)),
            saved_revision: report.reconciled.repairs.is_empty().then_some(0),
            ..Self::default()
        };
        LoadedDocument { open, report }
    }

    /// Open what a crashed session left unsaved, made consistent with `library` as a load is. It is
    /// dirty: its file, if it has one, holds an older version.
    pub(crate) fn restored(
        on_disk: Option<OnDisk>,
        document: ReadDocument,
        manifest: &Manifest,
        library: &Library,
    ) -> LoadedDocument {
        let (document, reconciled) = document.reconciled(library, manifest);
        let report = LoadReport {
            reconciled,
            refused_entries: Vec::new(),
        };
        let open = Self {
            document,
            file: on_disk.map(OpenFile::new),
            saved_revision: None,
            ..Self::default()
        };
        LoadedDocument { open, report }
    }

    /// Write the document to `path` with `library`'s manifest, and adopt it: its own file in the
    /// form that file has, another in the one its extension names. A failed one leaves it dirty; a file that changed since this document last read or wrote it is written
    /// over as `overwrite` says.
    pub(crate) fn save_to(
        &mut self,
        library: &Library,
        path: &Path,
        paths: SavedPaths,
        overwrite: Overwrite,
    ) -> Result<SaveReport, DocumentSaveError> {
        let target = match self.on_disk() {
            Some(own) if own.path == path => SaveTarget::in_place(own),
            _ => SaveTarget::new(path)?,
        };
        let target = SaveTarget {
            paths,
            replace: match overwrite {
                Overwrite::IfUnchanged => target.replace,
                Overwrite::Always => Replace::Any,
            },
            ..target
        };
        let report = document_file::save(&self.document, library, target)?;
        self.file = Some(OpenFile::new(report.on_disk.clone()));
        self.saved_revision = Some(self.content_revision);
        Ok(report)
    }
}

/// Who raised a batch of edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditSource {
    /// Input on a pane, whose graph becomes the active one.
    Pane,
    /// The app, as a job landed, a file was picked or the library moved: the person did not turn to
    /// the graph it writes, so the active one stays.
    App,
}

/// The file of an open document.
#[derive(Debug)]
struct OpenFile {
    /// What a recovery copy holds.
    at: OnDisk,
    /// The path of `at` with its links resolved, which the library's files compare with.
    canonical: PathBuf,
}

impl OpenFile {
    fn new(at: OnDisk) -> Self {
        Self {
            canonical: fs::resolved(&at.path),
            at,
        }
    }
}

/// What a save does with a file that changed since this document last read or wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Overwrite {
    /// Refuse with
    /// [`SaveCause::ChangedOnDisk`](crate::core::document_file::error::SaveCause::ChangedOnDisk).
    IfUnchanged,
    /// Write over it: the person was asked.
    Always,
}

/// A document a load opened, and what the load changed. The caller reports the changes after any
/// `succeeded(Document)` it raises, which would clear the status line.
#[derive(Debug)]
pub(crate) struct LoadedDocument {
    pub(crate) open: OpenDocument,
    pub(crate) report: LoadReport,
}

/// What an undo or a redo came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Replay {
    pub(crate) report: EditReport,
    /// The graph it changed, where no tab shows it, for a note to name.
    pub(crate) hidden: Option<GraphId>,
}

/// What the edits of one batch came to so far.
#[derive(Debug, Default)]
struct BatchRun {
    report: EditReport,
    /// It names the batch only if no step is outside.
    gesture: BatchGesture,
}

/// Which held gesture a batch's steps so far all belong to.
#[derive(Clone, Copy, Debug, Default)]
enum BatchGesture {
    #[default]
    Empty,
    /// Every step so far joins this gesture.
    One(GestureId),
    /// A step joins none, or two join different ones: the batch is a plain entry.
    Mixed,
}

impl BatchGesture {
    fn and(self, gesture: Option<GestureId>) -> Self {
        match (self, gesture) {
            (Self::Empty, Some(gesture)) => Self::One(gesture),
            (Self::One(open), Some(gesture)) if open == gesture => self,
            _ => Self::Mixed,
        }
    }

    const fn named(self) -> Option<GestureId> {
        match self {
            Self::One(gesture) => Some(gesture),
            Self::Empty | Self::Mixed => None,
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::path::Path;

    use scenarium::Library;

    use crate::core::document::Document;
    use crate::core::document_file;
    use crate::core::document_file::error::DocumentLoadError;
    use crate::core::open_document::{LoadedDocument, OpenDocument};

    impl OpenDocument {
        /// Open the file at `path`, what an archive bundles unpacked beside it on this thread.
        pub(crate) fn load(
            path: impl AsRef<Path>,
            library: &Library,
        ) -> Result<LoadedDocument, DocumentLoadError> {
            Ok(Self::from_loaded(
                document_file::load(path.as_ref())?,
                library,
            ))
        }

        pub(crate) fn over(document: Document) -> Self {
            Self {
                document,
                ..Self::default()
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::path::PathBuf;

    use crate::core::document::Document;
    use crate::core::document_file::document_format::DocumentFormat;
    use crate::core::document_file::on_disk::OnDisk;
    use crate::core::open_document::{OpenDocument, OpenFile};

    impl OpenDocument {
        pub(crate) const fn document_mut(&mut self) -> &mut Document {
            &mut self.document
        }

        pub(crate) const fn set_dirty(&mut self, dirty: bool) {
            self.saved_revision = if dirty {
                None
            } else {
                Some(self.content_revision)
            };
        }

        /// Count an edit of a definition, which is one of the saved content.
        pub(crate) const fn touch_definition(&mut self) {
            self.content_revision += 1;
            self.definition_revision += 1;
        }

        pub(crate) fn set_path(&mut self, path: PathBuf) {
            let format = DocumentFormat::of_path(&path).unwrap_or(DocumentFormat::Ron);
            self.file = Some(OpenFile::new(OnDisk {
                path,
                stamp: None,
                format,
            }));
        }
    }
}

#[cfg(test)]
mod tests;
