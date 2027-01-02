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
use palantir::{EditableLabel, Key, Modifiers};
use scenarium::{CompoundId, GraphId, Library};

use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::port_edit::PortEdit;
use crate::core::edit::preview_spawn::PreviewSpawn;
use crate::core::open_document::edit_report::EditReport;
use crate::core::open_document::{EditSource, OpenDocument, Replay};
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::gui::app::document_dialog::DocumentDialog;
use crate::gui::app::waiting::Awaited;
use crate::gui::command::{Availability, Command, SessionAsk};
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::MainWindow;
use crate::gui::main_window::dock_panes;
use crate::gui::stage::Stage;
use crate::gui::ui_action::{Ui, UiAction};

#[derive(Debug)]
pub(crate) struct Session {
    pub(crate) open: OpenDocument,
    /// Reset with the document: its gesture state and `NodeId`-keyed caches only mean anything
    /// against the graph they were built from.
    main_window: MainWindow,
    /// What asks the person about the document, gone with it.
    pub(super) dialog: Option<DocumentDialog>,
    /// The quit that waits for an export, or the archive that landed and waits for the open edit. A
    /// document that takes this one's place drops it.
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

    /// Ready the window for the frame's actions; see [`MainWindow::open_update`].
    pub(crate) fn open_update(&mut self, stage: &mut Stage<'_, AppCtx<'_>>) {
        let ctx = DocCtx {
            app: stage.ctx,
            open: &self.open,
        };
        self.main_window.open_update(&mut stage.with(ctx));
        self.drain(stage.ctx.library, stage.out, stage.status);
    }

    /// Have the panes follow the document the frame's actions left, once they and the shell's
    /// commands are done; see [`MainWindow::settle`]. Leaves the app tier queued for the shell.
    pub(crate) fn settle(&mut self, stage: &mut Stage<'_, AppCtx<'_>>) {
        let ctx = DocCtx {
            app: stage.ctx,
            open: &self.open,
        };
        self.main_window.settle(&mut stage.with(ctx));
        self.drain(stage.ctx.library, stage.out, stage.status);
    }

    /// Take one thing a person asked for on a widget, ahead of the frame's record. Leaves the app
    /// tier queued in the stage's requests for the shell.
    pub(crate) fn answer(&mut self, action: UiAction, stage: &mut Stage<'_, AppCtx<'_>>) {
        self.take(action, stage);
        self.drain(stage.ctx.library, stage.out, stage.status);
    }

    /// Queue what `action` asks for, the document's share in the stage's requests too.
    fn take(&mut self, action: UiAction, stage: &mut Stage<'_, AppCtx<'_>>) {
        match action {
            UiAction::Command { command, at } => {
                let active = self.open.document().workspace().active();
                self.raise(active, command, at, stage);
            }
            UiAction::PaneCommand { graph, command, at } => {
                self.raise(graph, command, Some(at), stage);
            }
            UiAction::App(command) => stage.out.push_app(command),
            UiAction::Tick(tick) => {
                if let Some(dialog) = &mut self.dialog {
                    dialog.tick(tick);
                }
            }
            UiAction::Document(request) => stage.out.document.push(request),
            UiAction::Interface { compound, edit } => {
                self.edit_interface(compound, edit, stage);
            }
            UiAction::SetConst { target, value } => {
                let graphs = &self.open.document().graphs;
                if let Some(request) = target.set(value, graphs, stage.ctx.library) {
                    stage.out.document.push(request);
                }
            }
            UiAction::Library { compound, action } => {
                let graph = GraphId::Compound(compound);
                if self.open.document().holds_tab(TabRef::Graph(graph)) {
                    let doc = DocCtx {
                        app: stage.ctx,
                        open: &self.open,
                    };
                    let ctx = GraphCtx::of(doc, graph);
                    self.main_window
                        .answer_library(compound, action, &mut stage.with(ctx));
                }
            }
            UiAction::Canvas { graph, action } => {
                if self.open.document().holds_tab(TabRef::Graph(graph)) {
                    let doc = DocCtx {
                        app: stage.ctx,
                        open: &self.open,
                    };
                    let ctx = GraphCtx::of(doc, graph);
                    self.main_window.answer_canvas(action, &mut stage.with(ctx));
                }
            }
            UiAction::Escape(mods) => self.escape(mods, stage),
            UiAction::RenameTab(compound) => {
                EditableLabel::start_editing(stage.commands, dock_panes::rename_wid(compound));
            }
            UiAction::AddPort { compound, side } => {
                if let Some(held) = self.open.document().graphs.compound(compound) {
                    let edit = PortEdit::add(side, &held.decl.interface);
                    self.edit_interface(compound, edit, stage);
                }
            }
            UiAction::AddPreview { graph, output, pos } => {
                let library = stage.ctx.library;
                if let Some(plan) = PreviewSpawn::plan(library, graph, output, pos) {
                    stage.out.document.push_plan(graph, plan);
                }
            }
            UiAction::Pin(held) => {
                if let Some(follower) = held.follower() {
                    self.turn_tab(follower, held, Navigation::Pin(held), stage);
                }
            }
            UiAction::Unpin(held) => {
                if let Some(follower) = held.follower() {
                    self.turn_tab(held, follower, Navigation::Unpin(held), stage);
                }
            }
            UiAction::Viewer { target, action } => {
                self.main_window.answer_viewer(target, action, stage);
            }
        }
    }

    /// Turn the tab `from` into `to` as `turn` says, with what its pane keeps: both or, where the
    /// document took either tab since the click, neither.
    fn turn_tab(
        &mut self,
        from: TabRef,
        to: TabRef,
        turn: Navigation,
        stage: &mut Stage<'_, AppCtx<'_>>,
    ) {
        let document = self.open.document();
        if document.workspace().layout().find_tab(from).is_some() && document.holds_tab(to) {
            self.main_window.turn_pane(from, to, stage);
            stage.out.document.navigate(turn);
        }
    }

    /// Esc acts once for the window: it takes back what any canvas on screen holds, under any
    /// modifiers, as those of a held drag are its own; a plain one with nothing held gives the
    /// window back from the tab that fills it, else clears the active graph's selection.
    fn escape(&mut self, mods: Modifiers, stage: &mut Stage<'_, AppCtx<'_>>) {
        let ctx = DocCtx {
            app: stage.ctx,
            open: &self.open,
        };
        if self.main_window.cancel(&mut stage.with(ctx)) || mods != Modifiers::NONE {
            return;
        }
        if ctx.document().workspace().filled().is_some() {
            stage.out.document.navigate(Navigation::Fill(None));
            return;
        }
        let graph = ctx.active();
        if !GraphCtx::of(ctx, graph).selected().is_empty() {
            stage
                .out
                .document
                .push_graph(graph, GraphIntent::clear_selection());
        }
    }

    /// Give the window to one pane ([`MainWindow::fill_target`]), or give it back, where a tab
    /// fills it.
    fn fill_window(&self, at: Option<Vec2>, stage: &mut Stage<'_, AppCtx<'_>>) {
        let tab = MainWindow::fill_target(stage.window, self.open.document(), at);
        stage.out.document.navigate(Navigation::Fill(tab));
    }

    fn edit_interface(
        &self,
        compound: CompoundId,
        edit: PortEdit,
        stage: &mut Stage<'_, AppCtx<'_>>,
    ) {
        let graphs = &self.open.document().graphs;
        if let Some(request) = edit.of(compound, graphs, stage.ctx.library) {
            stage.out.document.push(request);
        }
    }

    /// Apply what was raised against the document.
    fn drain(&mut self, library: &Library, out: &mut Requests, status: &mut StatusLog) {
        let report = self.open.drain_requests(&mut out.document, library);
        landed(&report, out, status);
    }

    /// Apply edits outside the frame's drain, as a blocking dialog's answer, as one undo entry.
    pub(super) fn apply_edits(
        &mut self,
        edits: impl IntoIterator<Item = DocumentRequest>,
        library: &Library,
        out: &mut Requests,
        status: &mut StatusLog,
    ) {
        let report = self.open.commit(edits, library, EditSource::App);
        landed(&report, out, status);
    }

    /// Take back the last edit. The graph it changed comes to the front, and a note names
    /// one no tab shows.
    pub(super) fn undo(&mut self, out: &mut Requests, status: &mut StatusLog) {
        let replay = self.open.undo();
        self.replayed(replay, "undid", out, status);
    }

    /// The mirror of [`Self::undo`].
    fn redo(&mut self, out: &mut Requests, status: &mut StatusLog) {
        let replay = self.open.redo();
        self.replayed(replay, "redid", out, status);
    }

    fn replayed(&self, replay: Replay, verb: &str, out: &mut Requests, status: &mut StatusLog) {
        let Replay { report, hidden } = replay;
        landed(&report, out, status);
        let Some(GraphId::Compound(id)) = hidden else {
            return;
        };
        let compound = self.open.document().graphs.compound(id);
        let name = &compound
            .expect("an undo writes a graph the document holds")
            .decl
            .name;
        status.warn(
            StatusFamily::Edit,
            format!("{verb} an edit in compound {name:?}, which no tab shows"),
        );
    }

    /// One record pass against `ctx`: authors the widget tree.
    pub(crate) fn record(&self, ui: &mut Ui, ctx: AppCtx<'_>, parts: WindowParts<'_>) {
        chords(ui);
        ui.on_key(Key::Escape, |press| UiAction::Escape(press.mods));
        self.main_window.record(
            ui,
            DocCtx {
                app: ctx,
                open: &self.open,
            },
            parts,
        );
    }

    /// Raise `command` against `graph`, where it is available there. What it asks of the session is
    /// answered here too, ahead of the actions that came after it.
    fn raise(
        &mut self,
        graph: GraphId,
        command: Command,
        at: Option<Vec2>,
        stage: &mut Stage<'_, AppCtx<'_>>,
    ) {
        if !self.open.document().holds_tab(TabRef::Graph(graph)) {
            return;
        }
        let ctx = GraphCtx::of(
            DocCtx {
                app: stage.ctx,
                open: &self.open,
            },
            graph,
        );
        if command.availability(ctx) == Availability::Unavailable {
            return;
        }
        match command.raise(ctx, at, stage.out, stage.status, stage.commands) {
            Some(SessionAsk::Canvas(action)) => {
                self.main_window.answer_canvas(action, &mut stage.with(ctx));
            }
            Some(SessionAsk::FillWindow { at }) => self.fill_window(at, stage),
            Some(SessionAsk::Undo) => self.undo(stage.out, stage.status),
            Some(SessionAsk::Redo) => self.redo(stage.out, stage.status),
            None => {}
        }
    }
}

/// Say what an edit came to, and owe the run it asks for.
fn landed(report: &EditReport, out: &mut Requests, status: &mut StatusLog) {
    report.report(status);
    out.note_edit(report.facts);
}

/// Give every command its chord, ahead of the window's widgets, so a dialog over them holds the
/// chords back. No focus test: palantir classes Ctrl+Z, X, C, V and A, Delete and a typed letter as a
/// focused field's own, so none of these comes while one is edited.
fn chords(ui: &mut Ui) {
    for command in Command::ALL {
        let edit = command.spec().open_edit;
        for chord in command.chords() {
            ui.on_shortcut_with(chord, edit, move |press| UiAction::Command {
                command,
                at: press.pointer_pos,
            });
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(feature = "internals")]
pub(crate) mod internals;
#[cfg(test)]
pub(crate) mod test_internals;

#[cfg(test)]
mod tests;
