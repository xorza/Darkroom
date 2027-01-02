//! [`Command`]: every action the editor offers by name.
//!
//! # Decisions
//!
//! - **One table.** A menu row, a toolbar chip, a chord and the node menu read a command's
//!   label, its chord and whether it is available here, and raise it through [`Command::raise`],
//!   so no two surfaces name or build one action apart. As Qt's `QAction` represents a command
//!   once for its menu, toolbar and shortcut ([QAction](https://doc.qt.io/qt-6/qaction.html)).
//!   Refused: a trait object a command, as the set is closed; a table a surface, which drifted
//!   to Delete beside Remove.
//! - **A command acts on the active graph and its selection**, read through the [`GraphCtx`] its
//!   caller hands it: the window's for the menu bar and the chords, the pane's own for a node's
//!   menu.
//! - **One label and one chord a command.** Refused: Ctrl+Y beside Ctrl+Shift+Z. Delete keeps
//!   Backspace beside it: a laptop keyboard may hold no Delete key.
//! - **The camera's commands are Sketch's**, Zoom to 100%, to Fit and to Selection on Ctrl+0, 1
//!   and 2 ([shortcuts](https://go.sketch.com/docs/shortcuts/mac)): Ctrl+digit is an
//!   accelerator, so it fires while a field has the focus and hangs on no keyboard layout.
//!   Refused: Figma's Shift+1 and Shift+2, which type a character.
//! - **Add Node is Shift+A**, Blender's. Refused: Tab, Houdini's and Nuke's, which palantir
//!   classes as focus travel.

pub(crate) mod clip_commands;

use std::collections::BTreeSet;

use common::ErrorChain;
use glam::Vec2;
use palantir::{DockOperation, Key, OpenEdit, Shortcut, ShortcutMods, UiCommands};
use scenarium::{CompoundId, GraphId, Node, NodeId, ProgramId, RunKind};

use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::{PaneKind, TabRef};
use crate::core::document::view_target::ViewTarget;
use crate::core::edit::collapse;
use crate::core::edit::compound_intent::{CompoundIntent, Mark};
use crate::core::edit::fragment;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::keeps_boundary::keeps_boundary;
use crate::core::edit::make_unique::MakeUnique;
use crate::core::edit::plan::Plan;
use crate::core::preferences::preference_edit::PreferenceEdit;
use crate::core::runtime_host::run_ask::RunAsk;
use crate::core::runtime_host::run_mode::RunMode;
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::gui::frame::app_command::{AppCommand, RunCommand, ViewCommand};
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::sheet::Sheet;
use crate::gui::frame::view_framing::{ViewFraming, ZoomStep};
use crate::gui::graph_ctx::GraphCtx;

/// Every action the editor offers by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Command {
    NewDocument,
    OpenDocument,
    SaveDocument,
    SaveDocumentAs,
    PackResources,
    CancelJob,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Duplicate,
    DuplicateWithWires,
    Delete,
    SelectAll,
    Rename,
    ZoomIn,
    ZoomOut,
    ZoomToActual,
    ZoomToFit,
    ZoomToSelection,
    ShowPane(PaneKind),
    ShowSheet(Sheet),
    CloseTab,
    FillWindow,
    CopyViewImage,
    SaveViewImage,
    Run,
    CancelRun,
    RunToSelection,
    ViewSelection,
    ToggleEvents,
    ToggleRunOnChange,
    AddNode,
    ReplaceNode,
    OpenCompound,
    CollapseToCompound,
    ExpandCompound,
    MakeUnique,
    MakeLocal,
    ToggleLock,
    ExportCompound,
    SelectGhosts,
    RemoveGhosts,
    RemoveUnusedCompounds,
}

/// What a command is called, the chord that raises it and what it needs on screen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CommandSpec {
    /// Title case; ends in an ellipsis when the command asks before it acts.
    pub(crate) label: &'static str,
    pub(crate) keys: Option<Shortcut>,
    pub(crate) scope: CommandScope,
    /// Keeps an open edit only where it reads no value and hides no field.
    pub(crate) open_edit: OpenEdit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandScope {
    /// The file's commands, the history, the run, the panes.
    Window,
    /// A pane that shows the graph it acts on, so Delete removes nothing nobody is looking at.
    Graph,
    /// [`Self::Graph`], and one that takes edits, which a locked or followed compound refuses.
    GraphEdit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    /// Raising it would change nothing: a greyed row, a chord that falls through.
    Unavailable,
    Available,
    /// In effect, and shown checked: a toggle that is on, a pane that is open.
    On,
}

/// What a raised command asks of the session itself.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SessionAsk {
    /// Of the pane of the graph it was raised against.
    Canvas(CanvasAction),
    /// Give the window to one pane, that at the pointer's place `at` before any other, or give it
    /// back.
    FillWindow {
        at: Option<Vec2>,
    },
    Undo,
    Redo,
}

impl Availability {
    const fn when(available: bool) -> Self {
        if available {
            Self::Available
        } else {
            Self::Unavailable
        }
    }

    const fn toggled(on: bool) -> Self {
        if on { Self::On } else { Self::Available }
    }
}

const CTRL_SHIFT: ShortcutMods = ShortcutMods::CTRL.union(ShortcutMods::SHIFT);

impl Command {
    /// Every command, a pane's once a kind, in the enum's order: what the chord read and the
    /// reference walk.
    pub(crate) const ALL: [Self; 48] = [
        Self::NewDocument,
        Self::OpenDocument,
        Self::SaveDocument,
        Self::SaveDocumentAs,
        Self::PackResources,
        Self::CancelJob,
        Self::Quit,
        Self::Undo,
        Self::Redo,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Duplicate,
        Self::DuplicateWithWires,
        Self::Delete,
        Self::SelectAll,
        Self::Rename,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomToActual,
        Self::ZoomToFit,
        Self::ZoomToSelection,
        Self::ShowPane(PaneKind::Viewer),
        Self::ShowPane(PaneKind::Inspector),
        Self::ShowSheet(Sheet::Preferences),
        Self::ShowSheet(Sheet::Keyboard),
        Self::CloseTab,
        Self::FillWindow,
        Self::CopyViewImage,
        Self::SaveViewImage,
        Self::Run,
        Self::CancelRun,
        Self::RunToSelection,
        Self::ViewSelection,
        Self::ToggleEvents,
        Self::ToggleRunOnChange,
        Self::AddNode,
        Self::ReplaceNode,
        Self::OpenCompound,
        Self::CollapseToCompound,
        Self::ExpandCompound,
        Self::MakeUnique,
        Self::MakeLocal,
        Self::ToggleLock,
        Self::ExportCompound,
        Self::SelectGhosts,
        Self::RemoveGhosts,
        Self::RemoveUnusedCompounds,
    ];

    pub(crate) const fn spec(self) -> CommandSpec {
        use CommandScope::{Graph, GraphEdit, Window};
        use OpenEdit::{Commit, Keep};
        const fn ctrl(c: char) -> Shortcut {
            Shortcut::ctrl(c)
        }
        const fn ctrl_shift(c: char) -> Shortcut {
            Shortcut::new(CTRL_SHIFT, Key::Char(c))
        }
        const fn key(key: Key) -> Shortcut {
            Shortcut::key(key)
        }
        let (label, keys, scope, open_edit) = match self {
            Self::NewDocument => ("New", Some(ctrl('N')), Window, Commit),
            Self::OpenDocument => ("Open\u{2026}", Some(ctrl('O')), Window, Commit),
            Self::SaveDocument => ("Save", Some(ctrl('S')), Window, Commit),
            Self::SaveDocumentAs => ("Save As\u{2026}", Some(ctrl_shift('S')), Window, Commit),
            Self::PackResources => ("Pack Resources", None, Window, Commit),
            Self::CancelJob => ("Cancel Pack or Open", None, Window, Commit),
            // Through the unsaved-changes prompt, as File ▸ Quit: palantir drops winit's default
            // macOS menu, so ⌘Q reaches the editor instead of ending it.
            Self::Quit => ("Quit", Some(ctrl('Q')), Window, Commit),
            Self::Undo => ("Undo", Some(ctrl('Z')), Window, Commit),
            Self::Redo => ("Redo", Some(ctrl_shift('Z')), Window, Commit),
            Self::Cut => ("Cut", Some(ctrl('X')), GraphEdit, Commit),
            Self::Copy => ("Copy", Some(ctrl('C')), Graph, Commit),
            Self::Paste => ("Paste", Some(ctrl('V')), GraphEdit, Commit),
            Self::Duplicate => ("Duplicate", Some(ctrl('D')), GraphEdit, Commit),
            Self::DuplicateWithWires => ("Duplicate with Incoming Wires", None, GraphEdit, Commit),
            Self::Delete => ("Delete", Some(key(Key::Delete)), GraphEdit, Commit),
            Self::SelectAll => ("Select All", Some(ctrl('A')), Graph, Commit),
            Self::Rename => ("Rename", Some(key(Key::F2)), GraphEdit, Commit),
            Self::ZoomIn => ("Zoom In", Some(ctrl('=')), Graph, Keep),
            Self::ZoomOut => ("Zoom Out", Some(ctrl('-')), Graph, Keep),
            Self::ZoomToActual => ("Zoom to 100%", Some(ctrl('0')), Graph, Keep),
            Self::ZoomToFit => ("Zoom to Fit", Some(ctrl('1')), Graph, Keep),
            Self::ZoomToSelection => ("Zoom to Selection", Some(ctrl('2')), Graph, Keep),
            Self::ShowPane(kind) => (kind.label(), None, Window, Commit),
            Self::ShowSheet(sheet) => {
                let keys = match sheet {
                    Sheet::Preferences => Some(ctrl(',')),
                    Sheet::Keyboard => None,
                };
                (sheet.label(), keys, Window, Commit)
            }
            Self::CloseTab => ("Close Tab", Some(ctrl('W')), Window, Commit),
            Self::FillWindow => (
                "Fill the Window",
                Some(Shortcut::new(ShortcutMods::SHIFT, Key::Char(' '))),
                Window,
                Commit,
            ),
            Self::CopyViewImage => ("Copy View as Image", None, Window, Commit),
            Self::SaveViewImage => ("Save View as PNG\u{2026}", None, Window, Commit),
            Self::Run => ("Run", Some(ctrl('R')), Window, Commit),
            Self::CancelRun => ("Cancel Run", None, Window, Commit),
            Self::RunToSelection => ("Run to Selected Node", None, Graph, Commit),
            Self::ViewSelection => ("Show in Viewer", Some(key(Key::Char('V'))), Graph, Commit),
            Self::ToggleEvents => ("Event Loop", None, Window, Commit),
            Self::ToggleRunOnChange => ("Run on Change", None, Window, Commit),
            Self::AddNode => (
                "Add Node\u{2026}",
                Some(Shortcut::new(ShortcutMods::SHIFT, Key::Char('A'))),
                GraphEdit,
                Commit,
            ),
            Self::ReplaceNode => ("Replace with\u{2026}", None, GraphEdit, Commit),
            Self::OpenCompound => ("Open", None, Graph, Commit),
            Self::CollapseToCompound => ("Collapse to Compound", None, GraphEdit, Commit),
            Self::ExpandCompound => ("Expand Compound", None, GraphEdit, Commit),
            Self::MakeUnique => ("Make Unique", None, GraphEdit, Commit),
            Self::MakeLocal => ("Make Local", None, Graph, Commit),
            Self::ToggleLock => ("Locked", None, Graph, Commit),
            Self::ExportCompound => ("Export Compound\u{2026}", None, Window, Commit),
            Self::SelectGhosts => ("Select Ghosts", None, Graph, Commit),
            Self::RemoveGhosts => ("Remove Ghosts", None, GraphEdit, Commit),
            Self::RemoveUnusedCompounds => ("Remove Unused Compounds", None, Window, Commit),
        };
        CommandSpec {
            label,
            keys,
            scope,
            open_edit,
        }
    }

    /// The command's keys, as a menu row and a chip's tooltip show them.
    pub(crate) const fn keys(self) -> Option<Shortcut> {
        self.spec().keys
    }

    /// Every chord that raises the command: its [`Self::keys`], and Backspace for Delete, as a
    /// laptop keyboard may hold no Delete key.
    pub(crate) fn chords(self) -> impl Iterator<Item = Shortcut> {
        let backspace = matches!(self, Self::Delete).then(|| Shortcut::key(Key::Backspace));
        self.keys().into_iter().chain(backspace)
    }

    /// Whether the command can be raised against `ctx`, the graph it acts on, and whether it
    /// shows checked. It reads the document and the frame's world alone, so a row drawn in the
    /// record and a chord read in the input stage answer alike.
    pub(crate) fn availability(self, ctx: GraphCtx<'_>) -> Availability {
        let document = ctx.document();
        let scope = self.spec().scope;
        if scope != CommandScope::Window {
            let shown = TabRef::Graph(ctx.graph());
            if !document.workspace().shown_tabs().any(|tab| tab == shown) {
                return Availability::Unavailable;
            }
        }
        // A tie is view data, which a graph that takes no edit still gives up.
        if scope == CommandScope::GraphEdit
            && document.read_only(ctx.graph()).is_some()
            && !(self == Self::Delete && ctx.selected().iter().any(|item| item.node().is_none()))
        {
            return Availability::Unavailable;
        }
        let activity = ctx.app.worker_record.activity();
        match self {
            Self::NewDocument
            | Self::OpenDocument
            | Self::SaveDocument
            | Self::SaveDocumentAs
            | Self::Quit
            // The clipboard is read on the raise, as holding a clip it does not fit is a
            // warning worth its words.
            | Self::Paste
            | Self::ZoomIn
            | Self::ZoomOut
            | Self::ZoomToActual
            | Self::ZoomToFit
            | Self::CopyViewImage
            | Self::SaveViewImage
            | Self::ShowSheet(_)
            | Self::AddNode => Availability::Available,
            Self::PackResources => Availability::when(ctx.app.job.is_none()),
            Self::CancelJob => {
                Availability::when(ctx.app.job.is_some_and(|job| job.kind.takes_cancel()))
            }
            Self::Undo => Availability::when(ctx.open.can_undo()),
            Self::Redo => Availability::when(ctx.open.can_redo()),
            Self::Cut | Self::Copy | Self::Duplicate | Self::DuplicateWithWires => {
                Availability::when(selects_copyable(ctx))
            }
            Self::Delete => Availability::when(selects_removable(ctx)),
            Self::SelectAll => {
                let view = ctx.view();
                Availability::when(!view.node_placements.is_empty() || !view.ties.is_empty())
            }
            Self::Rename => Availability::when(only_live_node(ctx).is_some()),
            Self::ZoomToSelection => Availability::when(!ctx.selected().is_empty()),
            Self::CollapseToCompound => Availability::when(selects_copyable(ctx)),
            Self::ShowPane(kind) => {
                let tab = kind.tab();
                Availability::toggled(document.workspace().layout().all_tabs().any(|open| open == tab))
            }
            Self::CloseTab => Availability::when(closable_tab(ctx).is_some()),
            Self::FillWindow => {
                let workspace = document.workspace();
                if workspace.filled().is_some() {
                    Availability::On
                } else {
                    Availability::when(workspace.fillable().is_some())
                }
            }
            Self::Run => Availability::when(activity.run != Some(RunKind::Asked)),
            Self::CancelRun => Availability::when(activity.run.is_some()),
            Self::RunToSelection => Availability::when(runnable(ctx).is_some()),
            Self::ViewSelection => Availability::when(viewable(ctx).is_some()),
            Self::ToggleEvents => Availability::toggled(activity.event_loop),
            Self::ToggleRunOnChange => {
                Availability::toggled(ctx.app.preferences.run_mode == RunMode::OnChange)
            }
            Self::ReplaceNode => Availability::when(replaceable(ctx).is_some()),
            Self::OpenCompound | Self::ExpandCompound => {
                Availability::when(only_instance(ctx).is_some())
            }
            // Offered once another node places the compound too: a copy for its every
            // instance is the compound itself.
            Self::MakeUnique => {
                let picked = selected_nodes(ctx);
                Availability::when(
                    MakeUnique::placed(document, ctx.graph(), &picked)
                        .is_some_and(|id| document.graphs.uses(id).count() > picked.len()),
                )
            }
            Self::MakeLocal => Availability::when(
                only_instance(ctx).is_some_and(|instance| document.sides[&instance.compound].marks.follows),
            ),
            Self::ToggleLock => match only_instance(ctx) {
                Some(instance) => {
                    Availability::toggled(document.sides[&instance.compound].marks.locked)
                }
                None => Availability::Unavailable,
            },
            Self::ExportCompound => {
                Availability::when(exported(ctx).is_some() && ctx.app.job.is_none())
            }
            Self::SelectGhosts | Self::RemoveGhosts => {
                let held = ctx.body();
                Availability::when(
                    held.ghost_nodes().len() > 0 || !held.ghost_wiring().is_empty(),
                )
            }
            Self::RemoveUnusedCompounds => {
                Availability::when(!document.unused_compounds().is_empty())
            }
        }
    }

    /// Raise the command against `ctx`, the active graph's: graph edits as intents, the file, run
    /// and view as [`AppCommand`]s for `App` to run next, a pane as the dock operation that shows
    /// it. What only the session can do comes back, for it to answer. `at` is the pointer's place.
    /// The caller found the command available; one whose target went since raises nothing.
    #[must_use = "the session answers it"]
    pub(crate) fn raise(
        self,
        ctx: GraphCtx<'_>,
        at: Option<Vec2>,
        out: &mut Requests,
        status: &mut StatusLog,
        commands: &mut UiCommands,
    ) -> Option<SessionAsk> {
        let (graph, document, library) = (ctx.graph(), ctx.document(), ctx.app.library);
        match self {
            Self::NewDocument => out.push_app(AppCommand::New),
            Self::OpenDocument => out.push_app(AppCommand::Open),
            Self::SaveDocument => out.push_app(AppCommand::Save),
            Self::SaveDocumentAs => out.push_app(AppCommand::SaveAs),
            Self::PackResources => out.push_app(AppCommand::PackResources),
            Self::CancelJob => out.push_app(AppCommand::CancelJob),
            Self::Quit => out.push_app(AppCommand::Quit),
            Self::Undo => return Some(SessionAsk::Undo),
            Self::Redo => return Some(SessionAsk::Redo),
            Self::ShowSheet(sheet) => out.push_app(AppCommand::Sheet(Some(sheet))),
            Self::FillWindow => return Some(SessionAsk::FillWindow { at }),
            Self::Cut => {
                let taken = clip_commands::copy(ctx, commands);
                out.document
                    .extend_graph(graph, GraphIntent::remove(&taken));
            }
            Self::Copy => {
                clip_commands::copy(ctx, commands);
            }
            Self::Paste => return Some(SessionAsk::Canvas(CanvasAction::Paste { at })),
            // Duplicate drops the wires from producers outside the selection.
            Self::Duplicate => duplicate(ctx, IncomingWires::Drop, out),
            Self::DuplicateWithWires => duplicate(ctx, IncomingWires::Keep, out),
            // One intent a member, batched into one undo entry by the drain.
            Self::Delete => out
                .document
                .extend_graph(graph, GraphIntent::remove(ctx.selected())),
            Self::SelectAll => {
                let view = ctx.view();
                let nodes = view.node_placements.keys().copied().map(ItemId::Node);
                let ties = view.ties.keys().copied().map(ItemId::Tie);
                out.document.push_graph(
                    graph,
                    GraphIntent::SetSelection {
                        to: nodes.chain(ties).collect::<BTreeSet<_>>(),
                    },
                );
            }
            Self::Rename => {
                return only_live_node(ctx)
                    .map(|node_id| SessionAsk::Canvas(CanvasAction::Rename(node_id)));
            }
            Self::ZoomIn => {
                return Some(SessionAsk::Canvas(CanvasAction::Frame(ViewFraming::Step(
                    ZoomStep::In,
                ))));
            }
            Self::ZoomOut => {
                return Some(SessionAsk::Canvas(CanvasAction::Frame(ViewFraming::Step(
                    ZoomStep::Out,
                ))));
            }
            Self::ZoomToActual => {
                return Some(SessionAsk::Canvas(CanvasAction::Frame(ViewFraming::Actual)));
            }
            Self::ZoomToFit => {
                return Some(SessionAsk::Canvas(CanvasAction::Frame(ViewFraming::Fit)));
            }
            Self::ZoomToSelection => {
                return Some(SessionAsk::Canvas(CanvasAction::Frame(
                    ViewFraming::Selection,
                )));
            }
            Self::ShowPane(kind) => {
                out.document.navigate(Navigation::Show(kind.tab()));
                // A node that is no preview keeps its picture only while a viewer shows it.
                if let (PaneKind::Viewer, Some(program_id)) =
                    (kind, document.workspace().shown_in(ViewTarget::Active))
                    && !ctx.app.previews.holds(program_id)
                {
                    out.push_app(AppCommand::Run(RunCommand::Ask(RunAsk::View(program_id))));
                }
            }
            Self::CloseTab => {
                if let Some(tab) = closable_tab(ctx) {
                    out.document
                        .navigate(Navigation::Arrange(DockOperation::CloseTab { tab }));
                }
            }
            Self::CopyViewImage => out.push_app(AppCommand::View(ViewCommand::CopyImage)),
            Self::SaveViewImage => out.push_app(AppCommand::View(ViewCommand::SaveImage)),
            Self::Run => out.push_app(AppCommand::Run(RunCommand::Ask(RunAsk::Sinks))),
            Self::CancelRun => out.push_app(AppCommand::Run(RunCommand::Cancel)),
            Self::RunToSelection => {
                if let Some(program_id) = runnable(ctx) {
                    out.push_app(AppCommand::Run(RunCommand::Ask(RunAsk::Node(program_id))));
                }
            }
            Self::ViewSelection => {
                if let Some(program_id) = viewable(ctx) {
                    out.push_app(AppCommand::Look(program_id));
                }
            }
            Self::ToggleEvents => {
                let command = if ctx.app.worker_record.activity().event_loop {
                    RunCommand::StopEvents
                } else {
                    RunCommand::Ask(RunAsk::EventLoop)
                };
                out.push_app(AppCommand::Run(command));
            }
            Self::ToggleRunOnChange => {
                out.push_app(AppCommand::Prefer(PreferenceEdit::RunMode(
                    ctx.app.preferences.run_mode.toggled(),
                )));
            }
            Self::AddNode => return Some(SessionAsk::Canvas(CanvasAction::AddNode { at })),
            Self::ReplaceNode => {
                let replace = |node_id| SessionAsk::Canvas(CanvasAction::Replace { node_id, at });
                return replaceable(ctx).map(replace);
            }
            Self::OpenCompound => {
                if let Some(instance) = only_instance(ctx) {
                    let through = ctx.through().map(|path| path.child(instance.node_id));
                    out.document.navigate(Navigation::Enter {
                        compound: instance.compound,
                        through,
                    });
                }
            }
            Self::CollapseToCompound => {
                match collapse::collapse(document, graph, library, ctx.selected()) {
                    Some(Ok(plan)) => out.document.push_plan(graph, plan),
                    Some(Err(refusal)) => {
                        let line = ErrorChain::new(&refusal).to_string();
                        status.warn(StatusFamily::Edit, line);
                    }
                    None => {}
                }
            }
            Self::ExpandCompound => {
                if let Some(instance) = only_instance(ctx) {
                    let plan = collapse::expand(document, graph, library, instance.node_id);
                    out.document.push_plan(graph, plan);
                }
            }
            // Planned on the raise alone, as a plan copies the whole definition.
            Self::MakeUnique => {
                if let Some(unique) = MakeUnique::plan(document, graph, &selected_nodes(ctx)) {
                    out.document.push_plan(graph, unique.plan);
                }
            }
            Self::MakeLocal => {
                if let Some(instance) = only_instance(ctx) {
                    out.document.push_compound(CompoundIntent::SetMark {
                        id: instance.compound,
                        to: Mark::Follows(false),
                    });
                }
            }
            Self::ToggleLock => {
                if let Some(instance) = only_instance(ctx) {
                    out.document.push_compound(CompoundIntent::SetMark {
                        id: instance.compound,
                        to: Mark::Locked(!document.sides[&instance.compound].marks.locked),
                    });
                }
            }
            Self::ExportCompound => {
                if let Some(compound) = exported(ctx) {
                    out.push_app(AppCommand::Export { compound });
                }
            }
            Self::SelectGhosts => out
                .document
                .push_graph(graph, GraphIntent::select_ghosts(ctx.body())),
            // One batch, so one undo entry.
            Self::RemoveGhosts => out
                .document
                .extend_graph(graph, GraphIntent::remove_ghosts(ctx.body())),
            // One batch, so one undo entry, outermost first so each removal holds.
            Self::RemoveUnusedCompounds => {
                for id in document.unused_compounds() {
                    out.document.push_compound(CompoundIntent::Remove { id });
                }
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug)]
struct Instance {
    node_id: NodeId,
    compound: CompoundId,
}

fn selected_nodes(ctx: GraphCtx<'_>) -> Vec<NodeId> {
    ctx.selected()
        .iter()
        .filter_map(|item| item.node())
        .collect()
}

/// The one selected node, when the graph holds it as a node and not as a ghost.
fn only_live_node(ctx: GraphCtx<'_>) -> Option<NodeId> {
    ctx.view()
        .only_selected_node()
        .filter(|&node_id| ctx.body().find(node_id).is_some())
}

fn only_instance(ctx: GraphCtx<'_>) -> Option<Instance> {
    let node_id = ctx.view().only_selected_node()?;
    let compound = ctx.body().find(node_id)?.compound()?;
    Some(Instance { node_id, compound })
}

/// Whether the selection holds a node a copy or a collapse takes ([`fragment::movable`]).
fn selects_copyable(ctx: GraphCtx<'_>) -> bool {
    fragment::movable(ctx.body(), ctx.selected())
        .next()
        .is_some()
}

/// Whether a Delete would take anything: a tie, a ghost node, or a node that is not a boundary
/// its compound keeps.
fn selects_removable(ctx: GraphCtx<'_>) -> bool {
    ctx.selected().iter().any(|item| {
        item.node()
            .is_none_or(|node_id| !keeps_boundary(ctx.body(), node_id))
    })
}

/// The program node a Run to Selected Node seeds: the one selected node, in the instance the
/// pane shows, when it runs.
fn runnable(ctx: GraphCtx<'_>) -> Option<ProgramId> {
    ctx.node(ctx.view().only_selected_node()?)
        .filter(|node| !node.ghost())?
        .runnable()
}

/// The program node the viewer shows for the one selected node.
fn viewable(ctx: GraphCtx<'_>) -> Option<ProgramId> {
    ctx.node(ctx.view().only_selected_node()?)?.viewable()
}

/// The node a Replace with… takes the place of: the one selected node, a ghost node included,
/// unless it is a boundary node.
fn replaceable(ctx: GraphCtx<'_>) -> Option<NodeId> {
    let node_id = ctx.view().only_selected_node()?;
    let boundary = ctx.body().find(node_id).and_then(Node::boundary);
    boundary.is_none().then_some(node_id)
}

/// The compound an Export writes: the one instance the selection holds, else the compound the
/// active pane shows.
fn exported(ctx: GraphCtx<'_>) -> Option<CompoundId> {
    only_instance(ctx)
        .map(|instance| instance.compound)
        .or_else(|| match ctx.graph() {
            GraphId::Compound(id) => Some(id),
            GraphId::Main => None,
        })
}

/// The tab a Close Tab closes: the one in front, unless it is the pinned main graph's.
fn closable_tab(ctx: GraphCtx<'_>) -> Option<TabRef> {
    let workspace = ctx.document().workspace();
    let tab = workspace.front_tab()?;
    (tab != workspace.layout().pinned()).then_some(tab)
}

fn duplicate(ctx: GraphCtx<'_>, incoming: IncomingWires, out: &mut Requests) {
    let graph = ctx.graph();
    let copies = GraphIntent::duplicate(ctx.document(), graph, ctx.app.library, incoming, || {
        NodeId::unique().as_u128()
    });
    let mut plan = Plan::default();
    plan.graph(graph, copies);
    out.document.push_plan(graph, plan);
}

#[cfg(test)]
pub(crate) mod test_internals {
    use palantir::Shortcut;

    use crate::gui::command::Command;

    impl Command {
        /// The command's keys, for a test that presses its chord.
        pub(crate) const fn chord_keys(self) -> Shortcut {
            self.keys().expect("the command has a chord")
        }
    }
}

#[cfg(test)]
mod tests;
