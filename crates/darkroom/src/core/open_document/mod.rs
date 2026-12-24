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

pub(crate) mod load_report;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::core::document::Document;
use crate::core::document::graph_revision::GraphRevision;
use crate::core::document::read_document::ReadDocument;
use crate::core::document::touched::Touched;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::edit_facts::EditFacts;
use crate::core::edit::error::IntentError;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::step::undo_step::UndoStep;
use crate::core::edit::undo_history::UndoHistory;
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::io::document::file_stamp::FileStamp;
use crate::core::io::document::saved_paths::SavedPaths;
use crate::core::io::document::{self, Replace, SaveReport};
use crate::core::open_document::load_report::LoadReport;
use crate::core::status_log::{StatusFamily, StatusLog};
use common::{ErrorChain, fs};
use scenarium::{GraphId, Library, Manifest};
use serde::{Deserialize, Serialize};

/// Byte budget for the undo history's packed entries; the oldest drop on overflow. It holds several
/// picks of thousands of files.
const UNDO_HISTORY_BYTES: usize = 16 << 20;

/// What applying [`UndoStep`]s obliges the caller to do, folded off the steps' own predicates.
/// Replay folds its steps from a callback while the history is mutably borrowed, so the commit
/// and replay paths each fold into one value and then spend it. `dirtied` lands on the document;
/// `facts` moves the graph revision and is reported up to the frontend.
#[derive(Default, Debug)]
struct StepSignals {
    dirtied: bool,
    facts: EditFacts,
}

impl StepSignals {
    fn fold(&mut self, step: &UndoStep) {
        self.dirtied |= step.dirties_document();
        self.facts |= step.facts();
        self.facts.committed = true;
    }

    /// Fold what one request came to: the steps it `landed` and a refusal.
    ///
    /// # Panics
    /// On a malformed intent; see [`OpenDocument::commit`].
    fn settle(&mut self, outcome: Result<(), IntentError>, landed: &[UndoStep]) {
        match outcome {
            Ok(()) => {}
            Err(IntentError::Refused(refusal)) => self.facts.refused = Some(refusal),
            Err(error @ IntentError::Malformed(_)) => panic!("{}", ErrorChain::new(&error)),
        }
        for step in landed {
            self.fold(step);
        }
    }
}

#[derive(Debug)]
pub(crate) struct OpenDocument {
    document: Document,
    /// Its file, once it has one.
    file: Option<OpenFile>,
    /// Whether `document` differs from its file. Set by any content-changing edit
    /// (including undo/redo replay), cleared by [`Self::save_to`]; navigation leaves it alone, see
    /// [`UndoStep::dirties_document`](crate::core::edit::step::undo_step::UndoStep::dirties_document).
    /// It can read dirty after an undo returns to the saved state, the safe direction.
    dirty: bool,
    /// The state of each graph's node set, moved by every edit, undo or redo that adds or removes
    /// one of its nodes; an unchanged graph is at the default revision.
    revisions: HashMap<GraphId, GraphRevision>,
    /// Moved by every edit, undo or redo that changes saved content, which the recovery copies.
    content_revision: u64,
    /// Moved by every edit, undo or redo that changes what a compound's digest or its last share
    /// reads ([`EditFacts::definition`]); caches of a value read off the definitions key on it. A
    /// drag leaves it.
    definition_revision: u64,
    /// This document's undo history; opening another file replaces the pair.
    history: UndoHistory,
    /// The steps of the batch [`Self::commit`] is recording, kept so edits allocate no list once
    /// grown. Empty between commits.
    batch: Vec<UndoStep>,
}

impl OpenDocument {
    /// The document File ▸ New and an empty launch open: no graph yet, on the workspace with the
    /// graph, the viewer and the inspector.
    pub(crate) fn new_document() -> Self {
        let mut open = Self::default();
        open.document.open_workspace();
        open
    }
}

impl Default for OpenDocument {
    /// An empty document with a fresh history, hand-written as the byte budget has no zero.
    fn default() -> Self {
        Self {
            document: Document::default(),
            file: None,
            dirty: false,
            revisions: HashMap::new(),
            content_revision: 0,
            definition_revision: 0,
            history: UndoHistory::new(UNDO_HISTORY_BYTES),
            batch: Vec::new(),
        }
    }
}

/// What a launch opened, and whether the remembered document failed to load, so the caller
/// forgets it and the next launch starts clean.
#[derive(Debug)]
pub(crate) struct Launched {
    pub(crate) open: OpenDocument,
    pub(crate) forgot_remembered: bool,
}

impl OpenDocument {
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

    pub(crate) const fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub(crate) fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub(crate) const fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Take everything `requests` holds for this document and apply it. Called three times a
    /// frame (after the navigation scan, the input stage, and the record), so a request raised in
    /// one phase lands before the next reads the document.
    #[must_use]
    pub(crate) fn drain_requests(
        &mut self,
        requests: &mut DocumentQueue,
        library: &Library,
    ) -> EditFacts {
        // Usually nothing is queued, and the commit is what allocates.
        if requests.is_empty() {
            return EditFacts::NONE;
        }
        self.commit(requests.drain(), library, EditSource::Pane)
    }

    /// Apply `queued`: a graph edit is built, applied and recorded; a view op goes straight to the
    /// layout.
    ///
    /// No-op and stale intents are dropped per intent, a refused
    /// [`Plan`](crate::core::edit::plan::Plan) whole, and an empty batch records nothing. A run of
    /// intents becomes one undo entry, and a batch whose every step joins a held gesture folds into
    /// that gesture's entry, so a drag held for N frames is one Ctrl+Z; a cancel takes the
    /// gesture's open entry back whole, then applies where it began as an edit of its own.
    ///
    /// Pane arrangement and entering are navigation whichever `source` raised them.
    ///
    /// Returns the [`EditFacts`] the batch changed, for whoever holds the `Ui`; the dirtied flag
    /// is landed here.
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
    ) -> EditFacts {
        debug_assert!(self.batch.is_empty(), "the last commit left steps behind");
        let mut run = BatchRun::default();
        for item in queued {
            if source == EditSource::Pane
                && let Some(graph) = item.graph()
            {
                self.document.activate(graph);
            }
            match item {
                DocumentRequest::Graph {
                    graph,
                    intent,
                    gesture,
                } => {
                    self.record(&mut run, gesture, |document, steps| {
                        intent.commit(document, graph, library, steps)
                    });
                }
                DocumentRequest::Cancel {
                    gesture,
                    graph,
                    otherwise,
                } => {
                    // The batch so far is its own entry, so the withdraw finds the gesture's entry
                    // as the frames before left it.
                    self.history.push(&mut self.batch, run.gesture.named());
                    run.gesture = BatchGesture::Empty;
                    self.history
                        .withdraw(gesture, &mut self.document, &mut |step| {
                            run.signals.fold(step);
                        });
                    self.record(&mut run, None, |document, steps| {
                        otherwise.commit(document, graph, library, steps)
                    });
                }
                // Pane arrangement is navigation: it records no step and breaks no run of edits.
                DocumentRequest::View(op) => self.document.apply_view(op),
                DocumentRequest::Enter { compound, through } => {
                    self.document.enter(compound, through);
                }
                DocumentRequest::Show(tab) => self.document.show_tab(tab),
                DocumentRequest::ShowPreview(program_id) => {
                    self.document.show_preview(program_id);
                }
                // An edit of the set of graphs joins the batch's entry, outside any gesture.
                DocumentRequest::Compound(intent) => {
                    self.record(&mut run, None, |document, steps| {
                        intent.commit(document, library, steps)
                    });
                }
                DocumentRequest::Plan { plan, .. } => {
                    self.record(&mut run, None, |document, steps| {
                        plan.commit(document, library, steps)
                    });
                }
            }
        }
        self.history.push(&mut self.batch, run.gesture.named());
        self.land(&run.signals)
    }

    /// Land one edit of a batch: `edit` applies its steps and pushes them onto the batch, and what
    /// they came to folds into `run`, as part of the held `gesture` or of none.
    ///
    /// # Panics
    ///
    /// On a malformed intent; see [`Self::commit`].
    fn record(
        &mut self,
        run: &mut BatchRun,
        gesture: Option<GestureId>,
        edit: impl FnOnce(&mut Document, &mut Vec<UndoStep>) -> Result<(), IntentError>,
    ) {
        let committed = self.batch.len();
        let outcome = edit(&mut self.document, &mut self.batch);
        run.signals.settle(outcome, &self.batch[committed..]);
        if self.batch.len() > committed {
            run.gesture = run.gesture.and(gesture);
        }
    }

    /// Replay the last entry backwards and report what it changed; a no-op with nothing to undo.
    #[must_use]
    pub(crate) fn undo(&mut self) -> EditFacts {
        let mut signals = StepSignals::default();
        self.history
            .undo(&mut self.document, &mut |step| signals.fold(step));
        self.land(&signals)
    }

    /// See [`Document::bring_forward`]: navigation, which records nothing and does not dirty.
    pub(crate) fn bring_forward(&mut self, touched: Touched) -> Option<GraphId> {
        self.document.bring_forward(touched)
    }

    /// Replay the next entry forwards, the mirror of [`Self::undo`].
    #[must_use]
    pub(crate) fn redo(&mut self) -> EditFacts {
        let mut signals = StepSignals::default();
        self.history
            .redo(&mut self.document, &mut |step| signals.fold(step));
        self.land(&signals)
    }

    /// Land folded [`StepSignals`], for the commit path and undo/redo replay. A debug build also
    /// checks that the edits left the document valid, so a step that forgets part of what it
    /// changes fails at the edit rather than at the next save.
    ///
    /// Returns the facts, whose effect is a *call* rather than a stored flag.
    #[must_use]
    fn land(&mut self, signals: &StepSignals) -> EditFacts {
        debug_assert!(
            self.document.validate().is_ok(),
            "the edits left the document invalid: {:?}",
            self.document.validate()
        );
        self.dirty |= signals.dirtied;
        if signals.dirtied {
            self.content_revision += 1;
        }
        if signals.facts.definition {
            self.definition_revision += 1;
        }
        if signals.facts.node_set {
            let touched = signals.facts.touched;
            for (graph, _) in self.document.graphs.graphs() {
                if touched.reaches(graph) {
                    let revision = self.revisions.entry(graph).or_default();
                    *revision = revision.next();
                }
            }
        }
        signals.facts
    }

    /// The content revision; see the field.
    pub(crate) const fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /// The definition revision; see the field.
    pub(crate) const fn definition_revision(&self) -> u64 {
        self.definition_revision
    }

    pub(crate) fn graph_revision(&self, graph: GraphId) -> GraphRevision {
        self.revisions.get(&graph).copied().unwrap_or_default()
    }

    /// Open the document at `path`, made consistent with `library` by [`ReadDocument::reconciled`]. A
    /// load that changed something leaves the document dirty.
    pub(crate) fn load(path: PathBuf, library: &Library) -> Result<Loaded, DocumentLoadError> {
        let document::Loaded {
            document,
            manifest,
            refused,
            stamp,
        } = document::load(&path)?;
        let (document, reconciled) = document.reconciled(library, &manifest);
        let report = LoadReport {
            reconciled,
            refused_entries: refused,
        };
        let open = Self {
            document,
            file: Some(OpenFile::new(OnDisk { path, stamp })),
            dirty: !report.reconciled.repairs.is_empty(),
            ..Self::default()
        };
        Ok(Loaded { open, report })
    }

    /// Open what a crashed session left unsaved, made consistent with `library` as a load is. It is
    /// dirty: its file, if it has one, holds an older version.
    pub(crate) fn restored(recovered: RecoveryFile<ReadDocument>, library: &Library) -> Loaded {
        let RecoveryFile {
            on_disk,
            manifest,
            document,
        } = recovered;
        let (document, reconciled) = document.reconciled(library, &manifest);
        let report = LoadReport {
            reconciled,
            refused_entries: Vec::new(),
        };
        let open = Self {
            document,
            file: on_disk.map(OpenFile::new),
            dirty: true,
            ..Self::default()
        };
        Loaded { open, report }
    }

    /// The document a launching frontend opens: its `argument` when the command line named a
    /// file, otherwise `remembered` when the preferences reopen it.
    ///
    /// A named file that fails to load degrades to an empty document rather than falling back to
    /// the remembered one, which would read as the file having loaded. Either way the remembered
    /// one stands: saving a command-line document is what makes it the remembered one. A failed
    /// load is reported to `status`, and a failed remembered one is
    /// [`Launched::forgot_remembered`].
    pub(crate) fn open_at_launch(
        argument: Option<PathBuf>,
        remembered: Option<&Path>,
        status: &mut StatusLog,
        library: &Library,
    ) -> Launched {
        let (path, is_remembered) = match (argument, remembered) {
            // Made absolute up front: a relative argument is against the shell's working
            // directory, which the file dialogs' anchor and the worker's disk cache outlive. One
            // that cannot be made absolute does not load, as memory holds every path absolute.
            (Some(argument), _) => match document::absolute_path(&argument) {
                Ok(path) => (path, false),
                Err(error) => {
                    status.error(
                        StatusFamily::Document,
                        format!(
                            "load failed: {}: {}",
                            argument.display(),
                            ErrorChain::new(&error)
                        ),
                    );
                    return Launched {
                        open: Self::new_document(),
                        forgot_remembered: false,
                    };
                }
            },
            (None, Some(remembered)) => (remembered.to_path_buf(), true),
            (None, None) => {
                return Launched {
                    open: Self::new_document(),
                    forgot_remembered: false,
                };
            }
        };
        match Self::load_or_report(path, library, status) {
            Some(loaded) => {
                loaded.report.report(status);
                Launched {
                    open: loaded.open,
                    forgot_remembered: false,
                }
            }
            None => Launched {
                open: Self::new_document(),
                forgot_remembered: is_remembered,
            },
        }
    }

    /// The document at `path`, or `None` with the failure reported to `status`. The caller
    /// reports the load's changes, after anything that would clear the status line.
    pub(crate) fn load_or_report(
        path: PathBuf,
        library: &Library,
        status: &mut StatusLog,
    ) -> Option<Loaded> {
        match Self::load(path, library) {
            Ok(loaded) => Some(loaded),
            Err(error) => {
                status.error(
                    StatusFamily::Document,
                    format!("load failed: {}", ErrorChain::new(&error)),
                );
                None
            }
        }
    }

    /// Write the document to `path` in the format its extension names, with `library`'s
    /// manifest, and adopt it. Clears [`dirty`](Self::dirty) only on success; a file that changed
    /// since this document last read or wrote it is written over as `overwrite` says.
    pub(crate) fn save_to(
        &mut self,
        library: &Library,
        path: &Path,
        paths: SavedPaths,
        overwrite: Overwrite,
    ) -> Result<SaveReport, DocumentSaveError> {
        let replace = match (overwrite, self.on_disk()) {
            (
                Overwrite::IfUnchanged,
                Some(OnDisk {
                    path: opened,
                    stamp: Some(stamp),
                }),
            ) if opened == path => Replace::Unchanged(*stamp),
            _ => Replace::Any,
        };
        let report = document::save(&self.document, library, path, paths, replace)?;
        self.file = Some(OpenFile::new(OnDisk {
            path: path.to_path_buf(),
            stamp: report.stamp,
        }));
        self.dirty = false;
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

/// Where the file of an open document is, and the version this session read or wrote last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OnDisk {
    pub(crate) path: PathBuf,
    /// `None` where the system states no time, and a save then asks nothing.
    pub(crate) stamp: Option<FileStamp>,
}

/// What a recovery copy holds of an open document, which is a [`Document`] to write and a
/// [`ReadDocument`] read back.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryFile<D> {
    /// So the first save after a restore still asks before it writes over another version; `None`
    /// too for a path that is not Unicode, which the text cannot hold.
    pub(crate) on_disk: Option<OnDisk>,
    pub(crate) manifest: Manifest,
    /// Its paths absolute, as memory holds them.
    pub(crate) document: D,
}

/// What a save does with a file that changed since this document last read or wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Overwrite {
    /// Refuse with [`DocumentSaveError::ChangedOnDisk`].
    IfUnchanged,
    /// Write over it: the person was asked.
    Always,
}

/// A document a load opened, and what the load changed. The caller reports the changes after any
/// `succeeded(Document)` it raises, which would clear the status line.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub(crate) open: OpenDocument,
    pub(crate) report: LoadReport,
}

/// What the edits of one batch came to so far.
#[derive(Debug, Default)]
struct BatchRun {
    signals: StepSignals,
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
    #[cfg(test)]
    use std::path::PathBuf;

    use crate::core::document::Document;
    use crate::core::open_document::OpenDocument;
    #[cfg(test)]
    use crate::core::open_document::{OnDisk, OpenFile};

    impl OpenDocument {
        pub(crate) fn over(document: Document) -> Self {
            Self {
                document,
                ..Self::default()
            }
        }

        #[cfg(test)]
        pub(crate) const fn document_mut(&mut self) -> &mut Document {
            &mut self.document
        }

        #[cfg(test)]
        pub(crate) const fn set_dirty(&mut self, dirty: bool) {
            self.dirty = dirty;
        }

        /// Count an edit of a definition, which is one of the saved content.
        #[cfg(test)]
        pub(crate) const fn touch_definition(&mut self) {
            self.content_revision += 1;
            self.definition_revision += 1;
        }

        #[cfg(test)]
        pub(crate) fn set_path(&mut self, path: PathBuf) {
            self.file = Some(OpenFile::new(OnDisk { path, stamp: None }));
        }
    }
}

#[cfg(test)]
mod tests;
