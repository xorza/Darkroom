//! The document being edited, and how a decoded one is made consistent.
//!
//! # Decisions
//!
//! - **A ghost is scenarium's.** A node its graph cannot hold is kept as a
//!   [`scenarium::GhostNode`], and each binding and subscription it cannot hold among its
//!   [`scenarium::GhostWiring`], so settings survive a library that lost a func or a port; the
//!   load is [`GraphSet::reconcile`]. Refused: dropping them, which loses the settings; remapping
//!   by port name, as a value whose meaning changed still goes through.
//! - **A graph with a ghost runs the rest.** A consumer a ghost node fed, or one whose wire is
//!   a ghost, sees an unbound input, as with a disabled producer. Refused: one ghost refusing
//!   every run.
//! - **A ghost node can be selected, moved and deleted, not edited or copied.** It has no ports
//!   and a read-only title, and a copy of a node that cannot run has little use.
//! - **An edit takes a ghost and never makes one.** Binding or clearing an input removes the
//!   ghost on it in the same step, and a removed node takes the ghosts that touch it; an undo
//!   puts each back. A ghost is made, or made live again, where a definition or a library moves
//!   under the graph: a load, an update, a replaced node, and what a paste or a place brings in.
//! - **View and layout state is repaired, not refused.** Refused: refusing the file, as a bad
//!   viewport alone would keep the graph closed.
//! - **A removal closes what stops resolving.** Every step that takes a node out, applied, undone
//!   or redone, ends in [`Document::prune_views`], which closes each tab and clears each `through`
//!   it broke; an undo does not reopen the tab. Refused: scanning every tab each frame.
//! - **The editor keeps a side beside each compound**: its view and the instance its pane shows
//!   it through. Refused: the view inside scenarium's `Compound`, which puts the editor's layout
//!   in the framework; a `GraphSet` generic over what a host keeps beside a compound, which
//!   threads a type parameter through the scope and the compile.
//! - **One pane per graph, shown through one instance.** The main graph has its tab and each
//!   compound at most one, whose `through` names the instance whose statuses, previews and timings
//!   it shows; opened from the palette it shows none. As Blender's Tab and ComfyUI's navigation
//!   bar.
//! - **Entering is navigation.** One `Enter` sets the side's `through`, opens or focuses the tab
//!   and makes the graph active, recording nothing. Refused: an undoable step, as the camera and
//!   the tabs stay out of the history.
//! - **An undo brings the graph it changes to the front** when its tab is open, and a note
//!   names it when not, so no undo changes only what is off screen.
//! - **An unused compound stays until removed**: the palette marks it, and the Graph menu's
//!   Remove Unused clears them, outermost first, in one entry. Refused: removal with the last
//!   instance, which loses work in Blender unless a fake user is set. Cost: a collapse and an
//!   expand leave one behind.

pub(crate) mod compound_side;
pub(crate) mod error;
pub(crate) mod free_name;
pub(crate) mod graph_revision;
pub(crate) mod graph_view;
pub(crate) mod inspect_target;
pub(crate) mod item_id;
pub(crate) mod navigation;
pub(crate) mod path_holder;
pub(crate) mod path_use;
pub(crate) mod read_document;
pub(crate) mod reconciled;
pub(crate) mod route;
pub(crate) mod sync_state;
pub(crate) mod tab_ref;
pub(crate) mod tie;
pub(crate) mod touched;
pub(crate) mod view_target;
pub(crate) mod viewport;
pub(crate) mod wire_key;
pub(crate) mod workspace;

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::mem;

use common::IntrospectEnum;
use lens::DisplayStretch;
use palantir::DockOperation;
use scenarium::{
    Compound, CompoundId, ConstValue, DetachedGhost, DetachedNode, Func, FuncId,
    Graph as CoreGraph, GraphId, GraphSet, InputPort, InstancePath, Library, Manifest, Node,
    NodeAddr, NodeDecl, NodeId, PathForm, ProgramId,
};
use serde::Serialize;

use crate::core::document::compound_side::{CompoundSide, ReadOnly};
use crate::core::document::error::DocumentValidationError;
use crate::core::document::free_name::free_name;
use crate::core::document::graph_view::GraphView;
use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::path_holder::PathHolder;
use crate::core::document::reconciled::{DocumentRepair, ForeignPath, Reconciled};
use crate::core::document::sync_state::{DefinitionDigest, OwnUntouched, UntouchedDigests};
use crate::core::document::tab_ref::TabRef;
use crate::core::document::touched::Touched;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::workspace::Workspace;
use crate::core::preview_func;

/// The thing being edited: its graphs and ghost nodes, the editor's view of each, and the workspace
/// that shows them.
///
/// One read from a file is a [`ReadDocument`](read_document::ReadDocument) until it is made
/// consistent, by [`Self::reconcile`] at load; every edit after keeps it so.
///
/// The fields an edit writes are public so a caller can borrow several at once; accessor methods
/// would each borrow the whole `Document`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct Document {
    /// Each graph holds only nodes its scope resolves, and keeps the rest as ghost nodes.
    pub(crate) graphs: GraphSet,
    /// Places every node and every ghost node of the main graph.
    pub(crate) main_view: GraphView,
    /// One per compound of `graphs`.
    pub(crate) sides: BTreeMap<CompoundId, CompoundSide>,
    /// How the window shows it, which no edit writes but to clear what it stopped holding.
    workspace: Workspace,
}

/// One graph of the document and its view, borrowed apart.
#[derive(Debug)]
pub(crate) struct GraphSlot<'a> {
    pub(crate) graph: &'a mut CoreGraph,
    pub(crate) view: &'a mut GraphView,
}

impl Document {
    pub(crate) const fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// Make `graph` the active one, where an open tab shows it.
    pub(crate) fn activate(&mut self, graph: GraphId) {
        self.workspace.activate(graph);
    }

    /// Move what the window shows, as `to` says: no edit, so it records nothing and leaves a clean
    /// document clean. A person clicks what the last frame showed, so a move to what the document
    /// no longer holds does nothing.
    ///
    /// # Panics
    /// On a camera that is not [valid](crate::core::document::viewport::Viewport::is_valid).
    pub(crate) fn navigate(&mut self, to: Navigation) {
        match to {
            Navigation::SetViewport { graph, to } => {
                assert!(to.is_valid(), "a canvas has no camera {to:?}");
                if holds_graph(&self.graphs, graph) {
                    self.slot_mut(graph).view.viewport = to;
                }
            }
            Navigation::Arrange(op) => {
                let brought = match op {
                    DockOperation::OpenTab { tab }
                    | DockOperation::ActivateTab { tab }
                    | DockOperation::MoveTab { tab, .. } => Some(tab),
                    DockOperation::CloseTab { .. }
                    | DockOperation::SetSize { .. }
                    | DockOperation::FocusGroup { .. } => None,
                };
                if brought.is_none_or(|tab| self.holds_tab(tab)) {
                    self.workspace.arrange(op, brought);
                }
            }
            Navigation::Enter { compound, through } => {
                let graph = GraphId::Compound(compound);
                if let Some(side) = self.sides.get_mut(&compound)
                    && through.is_none_or(|path| shows(&self.graphs, path, graph))
                {
                    side.through = through;
                    self.workspace.enter(graph);
                }
            }
            Navigation::Show(tab) => {
                if self.holds_tab(tab) {
                    self.workspace.show(tab);
                }
            }
            Navigation::Pin(tab) => {
                if self.holds_tab(tab) {
                    self.workspace.pin(tab);
                }
            }
            Navigation::Unpin(tab) => self.workspace.unpin(tab),
            Navigation::ViewNode(program_id) => {
                if self.holds_node(program_id) {
                    self.workspace.view_node(program_id);
                }
            }
            Navigation::Fill(tab) => self.workspace.fill(tab),
            Navigation::StretchView {
                program_id,
                stretch,
            } => {
                if self.holds_node(program_id) {
                    self.workspace.set_stretch(program_id, stretch);
                }
            }
        }
    }

    /// The view of `graph`.
    ///
    /// # Panics
    /// If the document holds no `graph`.
    pub(crate) fn view(&self, graph: GraphId) -> &GraphView {
        match graph {
            GraphId::Main => &self.main_view,
            GraphId::Compound(id) => &self.sides.get(&id).expect("each compound has a side").view,
        }
    }

    /// `graph` and its view, to write.
    ///
    /// # Panics
    /// As [`Self::view`].
    pub(crate) fn slot_mut(&mut self, graph: GraphId) -> GraphSlot<'_> {
        let view = match graph {
            GraphId::Main => &mut self.main_view,
            GraphId::Compound(id) => {
                &mut self
                    .sides
                    .get_mut(&id)
                    .expect("each compound has a side")
                    .view
            }
        };
        GraphSlot {
            graph: self.graphs.graph_mut(graph),
            view,
        }
    }

    /// The instance `graph`'s pane shows its run results through; `None` for a compound shown
    /// through none.
    ///
    /// # Panics
    /// If the document holds no `graph`.
    pub(crate) fn through(&self, graph: GraphId) -> Option<&InstancePath> {
        match graph {
            GraphId::Main => Some(&InstancePath::MAIN),
            GraphId::Compound(id) => self
                .sides
                .get(&id)
                .expect("each compound has a side")
                .through
                .as_ref(),
        }
    }

    /// Put `compound` into the document under `id`, with `side` beside it.
    ///
    /// # Panics
    /// If the document holds a compound under `id`.
    pub(crate) fn insert_compound(
        &mut self,
        id: CompoundId,
        compound: Compound,
        side: CompoundSide,
    ) {
        self.graphs.insert_compound(id, compound);
        let prev = self.sides.insert(id, side);
        assert!(prev.is_none(), "a compound id names one side");
    }

    /// Take compound `id` and its side out, close each tab and clear each `through` that stopped
    /// resolving.
    ///
    /// # Panics
    /// If the document holds no compound `id`, or a node places it.
    pub(crate) fn remove_compound(&mut self, id: CompoundId) -> (Compound, CompoundSide) {
        let compound = self
            .graphs
            .remove_compound(id)
            .expect("a removed compound is in the set");
        let side = self.sides.remove(&id).expect("each compound has a side");
        self.prune_views();
        (compound, side)
    }

    /// Put `compound` and its `view` in place of the definition held under `id`, its interface
    /// the same, then close each tab and clear each `through` that stopped resolving. The camera
    /// stays where it is, as it is navigation and no undo state. Returns what it replaced.
    ///
    /// # Panics
    /// As [`GraphSet::replace_compound`].
    pub(crate) fn replace_compound(
        &mut self,
        id: CompoundId,
        compound: Compound,
        view: GraphView,
    ) -> (Compound, GraphView) {
        let replaced = self.graphs.replace_compound(id, compound);
        let side = self.sides.get_mut(&id).expect("each compound has a side");
        let viewport = side.view.viewport;
        let view = mem::replace(&mut side.view, GraphView { viewport, ..view });
        self.prune_views();
        (replaced, view)
    }

    /// [`free_name()`] among the compounds' names but `except`'s, the one being renamed.
    pub(crate) fn free_compound_name(&self, wanted: &str, except: Option<CompoundId>) -> String {
        let held = self.graphs.compounds();
        let held = held.filter(|&(id, _)| Some(id) != except);
        free_name(
            wanted,
            held.map(|(_, compound)| compound.decl.name.as_str()),
        )
    }

    /// The compounds no node places, then those only they placed, in removal order. What Remove
    /// Unused takes out.
    pub(crate) fn unused_compounds(&self) -> Vec<CompoundId> {
        let mut unused: Vec<CompoundId> = Vec::new();
        // Each round finds at least one, or ends: bounded by the count of compounds.
        loop {
            let found: Vec<CompoundId> = self
                .graphs
                .compounds()
                .map(|(id, _)| id)
                .filter(|id| !unused.contains(id))
                .filter(|&id| {
                    self.graphs.uses(id).all(|addr| match addr.graph {
                        GraphId::Main => false,
                        GraphId::Compound(holder) => unused.contains(&holder),
                    })
                })
                .collect();
            if found.is_empty() {
                return unused;
            }
            unused.extend(found);
        }
    }

    /// Bring the graph an undo or a redo wrote to the front when it has a tab. Returns the graph
    /// left with no tab, for a note to name; `None` when the edit wrote no one graph, one
    /// on screen now, or one the document no longer holds, as a redo of its removal leaves it.
    pub(crate) fn bring_forward(&mut self, touched: Touched) -> Option<GraphId> {
        let Touched::Graph(graph) = touched else {
            return None;
        };
        if !holds_graph(&self.graphs, graph) {
            return None;
        }
        let tab = TabRef::Graph(graph);
        if self.workspace.layout().find_tab(tab).is_none() {
            return Some(graph);
        }
        self.workspace
            .arrange(DockOperation::ActivateTab { tab }, Some(tab));
        None
    }

    /// Drop a node of `graph`, its placement and its selection membership. What shows it stays for
    /// [`Self::prune_views`], as another node may take its place first.
    pub(crate) fn detach_node(&mut self, graph: GraphId, node_id: NodeId) -> DetachedNode {
        let slot = self.slot_mut(graph);
        unplace(slot.view, node_id);
        slot.graph.detach_node(node_id)
    }

    /// Point instance `node_id` of `graph` at `compound`, then clear each `through` and close each
    /// tab the change stopped resolving, as Make Unique's re-pointing leaves the original shown
    /// through it.
    ///
    /// # Panics
    /// If `graph` holds no node `node_id`.
    pub(crate) fn place_compound(&mut self, graph: GraphId, node_id: NodeId, compound: CompoundId) {
        self.slot_mut(graph)
            .graph
            .find_mut(node_id)
            .expect("a re-pointed instance is in its graph")
            .set_compound(compound);
        self.prune_views();
    }

    /// [`Self::detach_node`] for a ghost node.
    pub(crate) fn detach_ghost_node(&mut self, graph: GraphId, node_id: NodeId) -> DetachedGhost {
        let slot = self.slot_mut(graph);
        unplace(slot.view, node_id);
        slot.graph.detach_ghost_node(node_id)
    }

    /// Clear each stale `through`, then what of the workspace shows a graph or a node the document
    /// stopped holding. What it changed.
    pub(crate) fn prune_views(&mut self) -> Vec<DocumentRepair> {
        let mut repairs = Vec::new();
        for (&compound, side) in &mut self.sides {
            if let Some(path) = side.through
                && !shows(&self.graphs, path, GraphId::Compound(compound))
            {
                side.through = None;
                repairs.push(DocumentRepair::ThroughCleared { compound, path });
            }
        }
        repairs.extend(self.workspace.prune(&self.graphs));
        repairs
    }

    /// Whether `tab` may be open.
    pub(crate) fn holds_tab(&self, tab: TabRef) -> bool {
        holds_tab(&self.graphs, tab)
    }

    /// Whether the document shows `program_id`'s value: a preview node on its card, any other
    /// while a viewer is open on it. Stricter than [`Self::holds_node`]: the preview store holds
    /// textures as large as the device takes, so a value no one can look at releases at the next
    /// sweep.
    pub(crate) fn shows_value(&self, program_id: ProgramId) -> bool {
        self.holds_preview_node(program_id)
            || self.holds_node(program_id)
                && self
                    .workspace
                    .viewed_nodes()
                    .any(|shown| shown == program_id)
    }

    /// Whether `program_id` names a node the document holds, a ghost node not among them.
    pub(crate) fn holds_node(&self, program_id: ProgramId) -> bool {
        holds_node(&self.graphs, program_id)
    }

    /// Whether `program_id` names a preview node the document holds.
    pub(crate) fn holds_preview_node(&self, program_id: ProgramId) -> bool {
        self.graphs
            .graph_at(program_id.path())
            .is_some_and(|graph| is_preview_node(self.graphs.graph(graph), program_id.node_id()))
    }

    /// What the node `id` leads to declares now; `None` for a path an edit broke or a ghost node.
    pub(crate) fn program_decl<'a>(
        &'a self,
        library: &'a Library,
        id: ProgramId,
    ) -> Option<NodeDecl<'a>> {
        let graph = self.graphs.graph_at(id.path())?;
        let node = self.graphs.graph(graph).find(id.node_id())?;
        Some(self.graphs.scope(library, graph).decl(node))
    }

    /// The func program node `id` runs now; `None` too for a node with no body.
    pub(crate) fn program_func(&self, library: &Library, id: ProgramId) -> Option<FuncId> {
        let decl = self.program_decl(library, id)?;
        decl.func().map(Func::id)
    }

    /// What `node_id`, a node or a ghost node of `graph`, is called on every surface that names it:
    /// its title, or "Unnamed" for a blank one, so no surface reads blank and none invents a word
    /// of its own. `None` where the graph holds neither.
    pub(crate) fn node_name<'a>(
        &'a self,
        library: &'a Library,
        graph: GraphId,
        node_id: NodeId,
    ) -> Option<&'a str> {
        let held = self.graphs.graph(graph);
        let title = match held.ghost_node(node_id) {
            Some(ghost) => ghost.title(),
            None => self.graphs.scope(library, graph).title(held.find(node_id)?),
        };
        Some(if title.is_empty() { "Unnamed" } else { title })
    }

    /// The stretch `program_id`'s picture is shown through: the one a preview node's Display names,
    /// its own or through the instances that pass theirs to it, or the default where none binds
    /// one; and for any other node the one its viewers were given.
    pub(crate) fn preview_stretch(&self, program_id: ProgramId) -> DisplayStretch {
        if !self.holds_preview_node(program_id) {
            return self.workspace.stretch(program_id);
        }
        let port = InputPort::new(program_id.node_id(), preview_func::DISPLAY_PORT);
        self.graphs
            .constant_at(program_id.path(), port)
            .map_or_else(DisplayStretch::default, |value| {
                value
                    .as_enum()
                    .and_then(DisplayStretch::from_variant)
                    .expect("the const gate holds Display to a stretch's name")
            })
    }

    /// Make a decoded document consistent with itself and `library`, and report each change:
    /// [`GraphSet::reconcile`] the graphs, give each compound a side and drop each side of none,
    /// repair each view, and [`Self::prune_views`]. None of it is an edit,
    /// so each copy of a library compound that was untouched stays so. Afterwards
    /// [`Self::validate`] holds, and the graphs compile.
    ///
    /// `manifest` is what the document's file says each func declared at the save; a document
    /// made in memory has an empty one.
    pub(crate) fn reconcile(&mut self, library: &Library, manifest: &Manifest) -> Reconciled {
        let untouched = self.untouched();
        let mut repairs: Vec<DocumentRepair> = self
            .graphs
            .reconcile(library, manifest)
            .repairs
            .into_iter()
            .flat_map(|(graph, repairs)| {
                repairs
                    .into_iter()
                    .map(move |repair| DocumentRepair::Graph { graph, repair })
            })
            .collect();
        let Self {
            graphs,
            main_view,
            sides,
            ..
        } = self;
        sides.retain(|&compound, _| {
            let held = graphs.compound(compound).is_some();
            if !held {
                repairs.push(DocumentRepair::SideDropped { compound });
            }
            held
        });
        for (compound, held) in graphs.compounds() {
            if let Entry::Vacant(side) = sides.entry(compound) {
                side.insert(CompoundSide::new(held.graph));
                repairs.push(DocumentRepair::SideAdded { compound });
            }
        }
        let mut repair = |graph, view: &mut GraphView| {
            view.repair(graphs.graph(graph), &mut |repair| {
                repairs.push(DocumentRepair::View { graph, repair });
            });
        };
        repair(GraphId::Main, main_view);
        for (&compound, side) in sides.iter_mut() {
            repair(GraphId::Compound(compound), &mut side.view);
        }
        repairs.extend(self.prune_views());
        self.settle(&untouched);
        debug_assert!(
            self.validate().is_ok(),
            "a reconciled document is consistent: {:?}",
            self.validate()
        );
        let mut foreign_paths = Vec::new();
        self.for_each_path(|holder, path| {
            if PathForm::of(path) == PathForm::Foreign {
                foreign_paths.push(ForeignPath {
                    holder,
                    path: path.to_string(),
                });
            }
        });
        Reconciled {
            repairs,
            foreign_paths,
            unknown_types: self.graphs.unknown_types(library),
        }
    }

    /// What is as it last synced with the library. Taken before a change of form that is no edit,
    /// for [`Self::settle`] after it.
    pub(crate) fn untouched(&self) -> UntouchedDigests {
        let mut untouched = UntouchedDigests::default();
        for (&id, side) in &self.sides {
            let Some(synced) = &side.marks.synced else {
                continue;
            };
            if self.graphs.compound(id).is_none() {
                continue;
            }
            if self.graphs.digest(id) == synced.local.whole {
                untouched.whole.push(id);
            }
            let shared = synced.local.own.iter();
            let own = shared.filter(|&(&definition, &digest)| {
                self.graphs.compound(definition).is_some()
                    && self.graphs.own_digest(definition) == digest
            });
            untouched
                .own
                .extend(own.map(|(&definition, _)| OwnUntouched {
                    holder: id,
                    definition,
                }));
        }
        untouched
    }

    /// Take each digest `untouched` names as it now stands for what its compound last synced.
    pub(crate) fn settle(&mut self, untouched: &UntouchedDigests) {
        for &id in &untouched.whole {
            let whole = self.graphs.digest(id);
            self.last_local(id).whole = whole;
        }
        for &OwnUntouched { holder, definition } in &untouched.own {
            let own = self.graphs.own_digest(definition);
            self.last_local(holder).own.insert(definition, own);
        }
    }

    fn last_local(&mut self, id: CompoundId) -> &mut DefinitionDigest {
        let side = self
            .sides
            .get_mut(&id)
            .expect("an untouched compound has a side");
        let synced = side.marks.synced.as_mut();
        &mut synced.expect("an untouched compound has synced").local
    }

    /// Check what [`Self::reconcile`] establishes that needs no library. A debug check: a
    /// document that fails it is a bug in the load or an edit.
    pub(crate) fn validate(&self) -> Result<(), DocumentValidationError> {
        for (graph, held) in self.graphs.graphs() {
            held.validate()
                .map_err(|source| DocumentValidationError::Graph { graph, source })?;
        }
        if let Some(compound) = self
            .graphs
            .compounds()
            .map(|(id, _)| id)
            .find(|id| !self.sides.contains_key(id))
            .or_else(|| {
                self.sides
                    .keys()
                    .copied()
                    .find(|&id| self.graphs.compound(id).is_none())
            })
        {
            return Err(DocumentValidationError::SideMismatch { compound });
        }
        for (graph, held) in self.graphs.graphs() {
            self.view(graph)
                .validate(held)
                .map_err(|source| DocumentValidationError::View { graph, source })?;
        }
        for (&compound, side) in &self.sides {
            if let Some(path) = side.through
                && !shows(&self.graphs, path, GraphId::Compound(compound))
            {
                return Err(DocumentValidationError::StaleThrough { compound, path });
            }
        }
        self.workspace.validate(&self.graphs)?;
        // A file holds relative paths; memory resolves each where it enters, so a relative one
        // here would be read against the working directory.
        let mut relative = None;
        self.for_each_path(|holder, path| {
            if relative.is_none() && PathForm::of(path) == PathForm::Relative {
                relative = Some(DocumentValidationError::RelativePath {
                    holder,
                    path: path.to_string(),
                });
            }
        });
        relative.map_or(Ok(()), Err)
    }

    /// Why `graph` takes no edit of its own, if it takes none: a compound that follows the
    /// library or is locked. The one answer the gate and every planner that writes a graph read.
    pub(crate) fn read_only(&self, graph: GraphId) -> Option<ReadOnly> {
        match graph {
            GraphId::Main => None,
            GraphId::Compound(id) => self.sides.get(&id).and_then(CompoundSide::read_only),
        }
    }

    /// Visits each path the document holds: a constant's in any graph, the ghost nodes' included,
    /// and an interface input's default.
    pub(crate) fn for_each_path(&self, mut visit: impl FnMut(PathHolder, &str)) {
        let mut visit_each = |holder, value: &ConstValue| {
            for path in value.as_fs_paths().into_iter().flatten() {
                visit(holder, path);
            }
        };
        for (graph, held) in self.graphs.graphs() {
            for (port, value) in held.constants() {
                visit_each(PathHolder::Input(NodeAddr::new(graph, port.node_id)), value);
            }
        }
        for (compound, held) in self.graphs.compounds() {
            for input in held.decl.interface.inputs() {
                if let Some(value) = &input.default_value {
                    let port = input.id;
                    visit_each(PathHolder::InterfaceDefault { compound, port }, value);
                }
            }
        }
    }

    /// Replace each path [`Self::for_each_path`] visits with `map`'s answer where it gives one.
    pub(crate) fn map_paths(&mut self, mut map: impl FnMut(&str) -> Option<String>) {
        let mut map_each = |value: &mut ConstValue| {
            for path in value.as_fs_paths_mut().into_iter().flatten() {
                if let Some(mapped) = map(path) {
                    *path = mapped;
                }
            }
        };
        let ids: Vec<GraphId> = self.graphs.graphs().map(|(graph, _)| graph).collect();
        for graph in ids {
            for value in self.graphs.graph_mut(graph).constants_mut() {
                map_each(value);
            }
        }
        self.graphs.retain_interface_defaults(|_, value| {
            map_each(value);
            true
        });
    }
}

fn unplace(view: &mut GraphView, node_id: NodeId) {
    view.node_placements.remove(&node_id);
    view.selected.remove(&ItemId::Node(node_id));
}

impl From<GraphSet> for Document {
    fn from(graphs: GraphSet) -> Self {
        let main_view = GraphView::new(graphs.main());
        let sides = graphs
            .compounds()
            .map(|(id, compound)| (id, CompoundSide::new(compound.graph)))
            .collect();
        Self {
            graphs,
            main_view,
            sides,
            workspace: Workspace::default(),
        }
    }
}

fn holds_graph(graphs: &GraphSet, graph: GraphId) -> bool {
    match graph {
        GraphId::Main => true,
        GraphId::Compound(id) => graphs.compound(id).is_some(),
    }
}

/// Whether `path` is the main graph's own path or ends in an instance whose expansion is `graph`.
fn shows(graphs: &GraphSet, path: InstancePath, graph: GraphId) -> bool {
    graphs.graph_at(path) == Some(graph)
}

/// Whether `graphs` hold the node `program_id` names, a ghost node not among them.
fn holds_node(graphs: &GraphSet, program_id: ProgramId) -> bool {
    graphs
        .graph_at(program_id.path())
        .is_some_and(|graph| graphs.graph(graph).find(program_id.node_id()).is_some())
}

/// Whether `tab` may be open over `graphs`: the following viewer and the selection's inspector
/// always, a graph's pane while the set holds the graph, a pinned viewer while its path names a
/// node, and a pinned inspector while its graph holds its node and its `through` names an instance
/// of that graph.
fn holds_tab(graphs: &GraphSet, tab: TabRef) -> bool {
    match tab {
        TabRef::Viewer(ViewTarget::Active) | TabRef::Inspector(InspectTarget::Selection) => true,
        TabRef::Graph(graph) => holds_graph(graphs, graph),
        TabRef::Viewer(ViewTarget::Node(program_id)) => holds_node(graphs, program_id),
        TabRef::Inspector(InspectTarget::Node { addr, through }) => {
            holds_graph(graphs, addr.graph)
                && graphs.graph(addr.graph).find(addr.node_id).is_some()
                && through.is_none_or(|path| shows(graphs, path, addr.graph))
        }
    }
}

fn is_preview_node(graph: &CoreGraph, node_id: NodeId) -> bool {
    graph
        .find(node_id)
        .and_then(Node::func_id)
        .is_some_and(preview_func::is_func)
}

#[cfg(feature = "internals")]
pub(crate) mod internals;

#[cfg(test)]
mod tests;
