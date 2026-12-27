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

use glam::Vec2;
use palantir::{Commands, EditableLabel, Menu, OpenEdit, RecordPass, Window};
use scenarium::{CompoundId, GraphId, Interface, Library, PortId};

use crate::core::document::tab_ref::TabRef;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::port_edit::PortEdit;
use crate::core::open_document::{EditSource, OpenDocument};
use crate::gui::app::awaited::Awaited;
use crate::gui::app::document_dialog::DocumentDialog;
use crate::gui::command::{Availability, Command};
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::MainWindow;
use crate::gui::main_window::dock_panes;
use crate::gui::pane::graph_ui::gesture::preview_drag::PreviewSpawn;
use crate::gui::ui_action::{Ui, UiAction};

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

    /// Take one thing a person asked for on a widget, ahead of the frame's record. Leaves the app
    /// tier queued in the stage's requests for the shell.
    pub(crate) fn answer(
        &mut self,
        window: &Window,
        action: UiAction,
        stage: &mut Stage<'_, AppCtx<'_>>,
        commands: &mut Commands<UiAction>,
    ) {
        match action {
            UiAction::Command { command, at } => {
                let active = self.open.document().active();
                self.raise(window, active, command, at, stage, commands);
            }
            UiAction::PaneCommand { graph, command, at } => {
                self.raise(window, graph, command, Some(at), stage, commands);
            }
            UiAction::App(command) => stage.out.push_app(command),
            UiAction::Document(request) => stage.out.document().push(request),
            UiAction::Interface { compound, edit } => {
                self.edit_interface(compound, |_| edit, stage);
            }
            UiAction::Library { compound, action } => {
                let graph = GraphId::Compound(compound);
                if self.open.document().holds_tab(TabRef::Graph(graph)) {
                    let doc = DocCtx::new(stage.ctx, &self.open);
                    let ctx = GraphCtx::of(doc, graph, window.display());
                    self.main_window
                        .answer_library(compound, action, &mut stage.with(ctx));
                }
            }
            UiAction::Canvas { graph, action } => {
                if self.open.document().holds_tab(TabRef::Graph(graph)) {
                    let doc = DocCtx::new(stage.ctx, &self.open);
                    let ctx = GraphCtx::of(doc, graph, window.display());
                    self.main_window.answer_canvas(
                        window,
                        graph,
                        action,
                        &mut stage.with(ctx),
                        commands,
                    );
                }
            }
            UiAction::OpenPortMenu { menu, at } => Menu::open_at(commands, menu, at),
            UiAction::RenameTab(compound) => {
                EditableLabel::start_editing(commands, dock_panes::rename_wid(compound));
            }
            UiAction::AddEvent(compound) => {
                let add = |interface: &Interface| PortEdit::AddEvent {
                    port: PortId::mint(|id| {
                        let mut events = interface.events().iter();
                        events.any(|event| event.id == id)
                    }),
                };
                self.edit_interface(compound, add, stage);
            }
            UiAction::AddPreview { graph, output, pos } => {
                let library = stage.ctx.library();
                if let Some(plan) = PreviewSpawn::plan(library, graph, output, pos) {
                    stage.out.push_plan(graph, plan);
                }
            }
            UiAction::FrameImage { target, view } => self.main_window.frame_image(target, view),
        }
        self.drain(stage.ctx.library(), stage.out);
    }

    fn edit_interface(
        &self,
        compound: CompoundId,
        edit: impl FnOnce(&Interface) -> PortEdit,
        stage: &mut Stage<'_, AppCtx<'_>>,
    ) {
        if let Some(held) = self.open.document().graphs.compound(compound) {
            let interface = &held.decl.interface;
            let to = edit(interface).apply(interface, stage.ctx.library());
            stage.out.push_compound(CompoundIntent::SetInterface {
                id: compound,
                to: Box::new(to),
            });
        }
    }

    /// The frame's input stage, once a frame ahead of the widgets: what input means to the dock and
    /// the canvas, drained so the pass's record sees it settled. Leaves the app tier queued in the
    /// stage's requests for the shell, and owes what the stage stranded of the canvas's cached
    /// geometry.
    ///
    /// Each phase ends in a drain, so the next sees what the previous asked for, and takes a
    /// stage over a `GraphCtx` composed from the document as the drain left it.
    ///
    /// 1. Navigation settles which tab is active: tab and chip clicks read off last frame's
    ///    responses. First, so a switched-to tab records in the same present's first pass.
    /// 2. Input reconciles pane visibility, rebuilds the canvas's projection, then emits the
    ///    input-derived graph mutations (drag, pan/zoom, wire commit). A canvas that just became
    ///    visible needs a relayout: it may never have recorded, and a dock op raises no geometry
    ///    signal of its own.
    fn input(&mut self, ui: &mut Ui, stage: &mut Stage<'_, AppCtx<'_>>) {
        let library = stage.ctx.library();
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
        let library = stage.ctx.library();
        chords(ui);
        self.main_window.record(
            ui,
            &mut stage.with(DocCtx::new(stage.ctx, &self.open)),
            parts,
        );
        self.drain(library, stage.out);
    }

    /// Raise `command` against `graph`, where it is available there. Undo and Redo apply here, so the
    /// tab one brings forward records in this frame; every other command goes through
    /// [`Command::raise`].
    fn raise(
        &mut self,
        window: &Window,
        graph: GraphId,
        command: Command,
        at: Option<Vec2>,
        stage: &mut Stage<'_, AppCtx<'_>>,
        commands: &mut Commands<UiAction>,
    ) {
        if !self.open.document().holds_tab(TabRef::Graph(graph)) {
            return;
        }
        let ctx = GraphCtx::of(DocCtx::new(stage.ctx, &self.open), graph, window.display());
        if command.availability(ctx) == Availability::Unavailable {
            return;
        }
        match command {
            Command::Undo => self.undo(stage.out),
            Command::Redo => self.redo(stage.out),
            _ => {
                let canvas = move |action| UiAction::Canvas { graph, action };
                command.raise(ctx, at, canvas, stage.out, commands);
            }
        }
    }

    /// Release the canvas's `NodeId`-keyed caches for nodes the document no longer holds. Driven
    /// once a frame by `App::sweep`, as [`Self::record`] runs twice on a frame with action input.
    pub(super) fn reconcile_caches(&mut self) {
        self.main_window.reconcile(&self.open);
    }
}

/// Give every command its chord, ahead of the window's widgets, so a dialog over them holds the
/// chords back. No focus test: palantir classes Ctrl+Z, X, C, V and A, Delete and a typed letter as a
/// focused field's own, so none of these comes while one is edited.
fn chords(ui: &mut Ui) {
    for command in Command::ALL {
        let edit = if command.keeps_edit() {
            OpenEdit::Keep
        } else {
            OpenEdit::Commit
        };
        for chord in command.chords() {
            ui.on_shortcut_with(chord, edit, move |press| UiAction::Command {
                command,
                at: press.pointer,
            });
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
pub(crate) mod test_internals;

#[cfg(test)]
mod tests;
