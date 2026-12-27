//! An editing session: the open document and the UI showing it, plus the per-frame pipeline that
//! runs one against the other.
//!
//! The two are one unit: opening a different file replaces both, as a UI that outlived its
//! document would hold gesture state and cached geometry keyed to nodes that no longer exist. Every
//! mutation is a call on [`OpenDocument`], which the session holds; the UI ([`MainWindow`]) only
//! reads a `&Document`.
//!
//! [`App`] owns the session and the runtime around it; the session decides what to ask for and
//! when, the document what an edit means, the UI what to draw and what to ask for next.
//!
//! [`App`]: crate::gui::app::App

use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::open_document::{EditSource, OpenDocument};
use crate::gui::command::{Availability, Command};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::held_ask::HeldAsk;
use crate::gui::frame::pane_ask::PaneAsk;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::MainWindow;
use crate::gui::ui_action::Ui;
use palantir::RecordPass;
use scenarium::{GraphId, Library};

use crate::gui::app::awaited::Awaited;
use crate::gui::app::document_dialog::DocumentDialog;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::window_parts::WindowParts;

/// One bit a command, for the chords a frame's read found pressed.
const _: () = assert!(Command::ALL.len() <= u64::BITS as usize);

#[derive(Debug)]
pub(crate) struct Session {
    pub(crate) open: OpenDocument,
    /// Reset with the document: its gesture state and `NodeId`-keyed caches only mean anything
    /// against the graph they were built from.
    main_window: MainWindow,
    /// What asks the person about the document, gone with it.
    pub(super) dialog: Option<DocumentDialog>,
    /// The open or the quit that waits for a file job. A document that takes this one's place drops
    /// it.
    pub(super) awaited: Option<Awaited>,
}

impl Session {
    pub(crate) fn new(open: OpenDocument) -> Self {
        Self {
            open,
            main_window: MainWindow::default(),
            dialog: None,
            awaited: None,
        }
    }

    /// Open a pass, ahead of its [`Self::record`]: the frame's first reads its input, and any other
    /// readies the panes alone.
    pub(crate) fn open_pass(&mut self, ui: &mut Ui, stage: &mut Stage<'_, AppCtx<'_>>) {
        match ui.record_pass() {
            RecordPass::First => self.input(ui, stage),
            RecordPass::Warmup | RecordPass::Second => self.settle(ui, stage),
        }
    }

    /// The frame's input stage, once a frame ahead of the widgets: everything input means against
    /// the document, drained so the pass's record sees it settled. Leaves the app tier queued
    /// in the stage's requests for the shell, and owes what the stage stranded of the canvas's
    /// cached geometry.
    ///
    /// Each phase ends in a drain, so the next sees what the previous asked for, and takes a
    /// stage over a `GraphCtx` composed from the document as the drain left it.
    ///
    /// 1. Navigation settles which tab is active: the frame's chords, an undo or a redo among
    ///    them, and tab and chip clicks read off last frame's responses. First, so a switched-to
    ///    tab records in the same present's first pass.
    /// 2. Input reconciles pane visibility, rebuilds the canvas's projection, then emits the
    ///    input-derived graph mutations (drag, pan/zoom, wire commit). A canvas that just became
    ///    visible needs a relayout: it may never have recorded, and a dock op raises no geometry
    ///    signal of its own.
    fn input(&mut self, ui: &mut Ui, stage: &mut Stage<'_, AppCtx<'_>>) {
        debug_assert!(stage.out.is_empty(), "the last frame left requests behind");
        let library = stage.ctx.library();
        self.read_chords(ui, stage);
        self.main_window
            .scan_navigation(ui, &mut stage.with(DocCtx::new(stage.ctx, &self.open)));
        self.drain(library, stage.out);

        self.main_window
            .input(ui, &mut stage.with(DocCtx::new(stage.ctx, &self.open)));
        self.drain(library, stage.out);
    }

    /// Apply what the frame raised against the document, and owe what that strands.
    fn drain(&mut self, library: &Library, requests: &mut Requests) {
        let facts = self.open.drain_requests(requests.document(), library);
        requests.land(facts);
    }

    /// Apply one edit outside the frame's drain, as a blocking dialog's answer.
    pub(crate) fn apply_edit(
        &mut self,
        graph: GraphId,
        intent: GraphIntent,
        library: &Library,
        requests: &mut Requests,
    ) {
        self.apply_edits([DocumentRequest::edit(graph, intent)], library, requests);
    }

    /// [`Self::apply_edit`] for several edits as one undo entry.
    pub(crate) fn apply_edits(
        &mut self,
        edits: impl IntoIterator<Item = DocumentRequest>,
        library: &Library,
        requests: &mut Requests,
    ) {
        requests.land(self.open.commit(edits, library, EditSource::App));
    }

    /// Take back the last edit. The graph it changed comes to the front, and the status bar names
    /// one no tab shows.
    pub(crate) fn undo(&mut self, requests: &mut Requests) {
        let facts = self.open.undo();
        requests.owe_after(facts);
        let hidden = self.open.bring_forward(facts.touched);
        self.name_hidden_edit("undid", hidden, requests);
    }

    /// The mirror of [`Self::undo`].
    pub(crate) fn redo(&mut self, requests: &mut Requests) {
        let facts = self.open.redo();
        requests.owe_after(facts);
        let hidden = self.open.bring_forward(facts.touched);
        self.name_hidden_edit("redid", hidden, requests);
    }

    fn name_hidden_edit(&self, verb: &str, hidden: Option<GraphId>, requests: &mut Requests) {
        let Some(GraphId::Compound(id)) = hidden else {
            return;
        };
        let name = &self
            .open
            .document()
            .graphs
            .compound(id)
            .expect("an undo writes a graph the document holds")
            .decl
            .name;
        requests.push_app(AppCommand::Warn(format!(
            "{verb} an edit in compound {name:?}, which no tab shows"
        )));
    }

    /// Ready the panes for a pass with no input to read, ahead of its [`Self::record`]: the
    /// warmup, and a second pass, which reads the rects of the pass before it.
    fn settle(&mut self, ui: &Ui, stage: &mut Stage<'_, AppCtx<'_>>) {
        let library = stage.ctx.library();
        self.main_window
            .settle(ui, &mut stage.with(DocCtx::new(stage.ctx, &self.open)));
        self.drain(library, stage.out);
    }

    /// One record pass against `stage`'s context: authors the widget tree, drains what it raises
    /// against the document, leaves the app tier queued for the shell, and owes what the pass
    /// stranded of the canvas's cached geometry. Resizes driven by something other than an
    /// `UndoStep`, as the header's elapsed-time label growing as a run reports, are not covered:
    /// they leave `CanvasGeometry`'s offsets stale for one frame rather than buying a pass.
    pub(crate) fn record(
        &mut self,
        ui: &mut Ui,
        stage: &mut Stage<'_, AppCtx<'_>>,
        parts: WindowParts<'_>,
    ) {
        debug_assert!(stage.out.is_empty(), "the last pass left requests behind");
        let library = stage.ctx.library();
        self.main_window.record(
            ui,
            &mut stage.with(DocCtx::new(stage.ctx, &self.open)),
            parts,
        );
        self.drain(library, stage.out);
    }

    /// Read every command's chord, and raise each that fired, one that reads what a field is editing
    /// once the field has committed.
    ///
    /// Every chord is read every frame, pressed or not: the read also watches it, and palantir's
    /// wake-gate delivers an off-focus press only for a chord watched the frame before. No focus
    /// test: palantir classes Ctrl+Z, X, C, V and A, Delete and a typed letter as a focused
    /// field's own, so those reads answer `false` while one is edited.
    fn read_chords(&mut self, ui: &mut Ui, stage: &mut Stage<'_, AppCtx<'_>>) {
        let mut fired = 0_u64;
        for (idx, command) in Command::ALL.into_iter().enumerate() {
            if command.chord_pressed(ui) {
                fired |= 1 << idx;
            }
        }
        for (idx, command) in Command::ALL.into_iter().enumerate() {
            if fired & (1 << idx) == 0 {
                continue;
            }
            if command.keeps_edit() || stage.out.hold(ui, HeldAsk::Chord(command)).is_some() {
                self.raise(ui, command, stage);
            }
        }
    }

    /// Raise `command` against the active graph, as its chord does, where it is available there, and
    /// apply what it asks of the document.
    ///
    /// Undo and Redo apply here so the tab one brings forward records in this frame's first pass;
    /// every other command goes through [`Command::raise`].
    pub(crate) fn raise(&mut self, ui: &Ui, command: Command, stage: &mut Stage<'_, AppCtx<'_>>) {
        let doc = DocCtx::new(stage.ctx, &self.open);
        let ctx = GraphCtx::of(doc, doc.active(), ui.display());
        if command.availability(ctx) == Availability::Unavailable {
            return;
        }
        match command {
            Command::Undo => self.undo(stage.out),
            Command::Redo => self.redo(stage.out),
            _ => command.raise(ui, ctx, stage.out),
        }
        self.drain(stage.ctx.library(), stage.out);
    }

    pub(crate) fn ask_pane(&mut self, graph: GraphId, ask: PaneAsk) {
        self.main_window.ask(graph, ask);
    }

    /// Release the canvas's `NodeId`-keyed caches for nodes the document no longer holds. Driven
    /// once a frame by `App::sweep`, as [`Self::record`] runs twice on a frame with action input.
    pub(super) fn reconcile_caches(&mut self) {
        self.main_window.reconcile(&self.open);
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
pub(crate) mod test_internals;

#[cfg(test)]
mod tests;
