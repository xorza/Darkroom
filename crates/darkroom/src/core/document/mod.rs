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
//!   puts each back. Only a load makes a ghost or makes one live again.
//! - **View and layout state is repaired, not refused.** Refused: refusing the file, as a bad
//!   viewport alone would keep the graph closed.
//! - **A removal closes what stops resolving.** Every removal, edit, undo or redo, goes through
//!   [`Document::remove_node`], which closes each tab and clears each `through` it broke; an
//!   undo does not reopen the tab. Refused: scanning every tab each frame.
//! - **The editor keeps a side beside each compound**: its view and the instance its pane shows
//!   it through. Refused: the view inside scenarium's `Compound`, which puts the editor's layout
//!   in the framework; a `GraphSet` generic over what a host keeps beside a compound, which
//!   threads a type parameter through the scope and the compile.
//! - **The window has one active graph**, the graph of the pane that last took input: the menu
//!   bar, the status bar, the selection's inspector and each shortcut act on it, and an edit that
//!   removes it hands that to the main graph. As VS Code's active editor, the one that
//!   "currently has focus"
//!   ([`window.activeTextEditor`](https://code.visualstudio.com/api/references/vscode-api)).
//!   Refused: the main graph's selection as the one selection; the active graph moved only by an
//!   edit, which leaves the menus on a pane no longer in front.
//! - **One pane per graph, shown through one instance.** The main graph has its tab and each
//!   compound at most one, whose `through` names the instance whose statuses, previews and timings
//!   it shows; opened from the palette it shows none. As Blender's Tab and ComfyUI's navigation
//!   bar.
//! - **Entering is navigation.** One `Enter` sets the side's `through`, opens or focuses the tab
//!   and makes the graph active, recording nothing. Refused: an undoable step, as the camera and
//!   the tabs stay out of the history.
//! - **An undo brings the graph it changes to the front** when its tab is open, and the status
//!   bar names it when not, so no undo changes only what is off screen.
//! - **An unused compound stays until removed**: the palette marks it, and the Graph menu's
//!   Remove Unused clears them, outermost first, in one entry. Refused: removal with the last
//!   instance, which loses work in Blender unless a fake user is set. Cost: a collapse and an
//!   expand leave one behind.

pub(crate) mod compound_side;
pub(crate) mod error;
pub(crate) mod graph_revision;
pub(crate) mod graph_view;
pub(crate) mod inspect_target;
pub(crate) mod item_id;
mod layout_file;
pub(crate) mod load_report;
pub(crate) mod pane_kind;
pub(crate) mod route;
pub(crate) mod tab_ref;
pub(crate) mod tie;
pub(crate) mod view_target;
pub(crate) mod viewport;
pub(crate) mod wire_key;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::slice;

use glam::Vec2;
use lens::DisplayStretch;
use palantir::{DockDrop, DockOperation, DockState, SplitHalf, SplitSide, SplitSize, TabGroup};
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, DetachedGhost, DetachedNode, Graph as CoreGraph,
    GraphId, GraphSet, InputPort, InstancePath, Library, Manifest, Node, NodeAddr, NodeId,
    PathForm, ProgramId,
};
use serde::{Deserialize, Serialize};

use crate::core::document::compound_side::{CompoundSide, ReadOnly};
use crate::core::document::error::DocumentValidationError;
use crate::core::document::graph_view::{GraphView, NodePlacement};
use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::item_id::ItemId;
use crate::core::document::load_report::{DocumentRepair, ForeignPath, LoadReport, ViewRepair};
use crate::core::document::route::Route;
use crate::core::document::tab_ref::{TabHome, TabRef};
use crate::core::document::tie::{TieAngle, TieId};
use crate::core::document::view_target::ViewTarget;
use crate::core::document::viewport::Viewport;
use crate::core::edit::edit_facts::Touched;
use crate::core::edit::free_name::free_name;
use crate::core::preview_sink;

/// The thing being edited: its graphs and ghost nodes, the editor's view of each, and the pane
/// layout showing them.
///
/// A decoded document is made consistent once, by [`Self::reconcile`] at load; every edit after
/// keeps it so.
///
/// The fields are public so a caller can borrow several at once; accessor methods would each
/// borrow the whole `Document`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Document {
    /// Each graph holds only nodes its scope resolves, and keeps the rest as ghost nodes.
    pub(crate) graphs: GraphSet,
    /// Places every node and every ghost node of the main graph.
    pub(crate) main_view: GraphView,
    /// One per compound of `graphs`.
    pub(crate) sides: BTreeMap<CompoundId, CompoundSide>,
    /// The pane arrangement. Mutated only through a `DockOperation`, none of which is undoable.
    #[serde(with = "layout_file")]
    pub(crate) layout: DockState<TabRef>,
    /// The graph the window's commands act on. View state, not undoable; a request against a
    /// graph makes it the active one.
    pub(crate) active: GraphId,
    /// The preview the following viewer shows, the one last pressed. View state, saved and not
    /// undoable; `None` until a press, and again once its path stops naming a preview.
    pub(crate) active_preview: Option<ProgramId>,
}

/// One graph of the document and its view, borrowed apart.
#[derive(Debug)]
pub(crate) struct GraphSlot<'a> {
    pub(crate) graph: &'a mut CoreGraph,
    pub(crate) view: &'a mut GraphView,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            graphs: GraphSet::default(),
            main_view: GraphView::default(),
            sides: BTreeMap::new(),
            layout: new_layout(),
            active: GraphId::Main,
            active_preview: None,
        }
    }
}

impl Document {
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

    /// Apply a change of the pane arrangement, then make the graph the focused pane shows the
    /// active one, since a tab picked or a pane focused is input on that pane. A focused pane
    /// that shows no graph leaves the active graph as it was.
    pub(crate) fn apply_view(&mut self, op: DockOperation<TabRef>) {
        self.layout.apply(op);
        let focused = self.layout.focused();
        if let Some(TabRef::Graph(graph)) = self.layout.group(focused).map(TabGroup::active_tab) {
            self.active = graph;
        }
    }

    /// Bring `tab` into view: where it is open, make it its group's visible tab; else open it in
    /// its [`home`](TabRef::home). The group that had the focus keeps its tab and the focus, so
    /// an Inspect pressed on a node leaves that node's pane in front.
    ///
    /// A sidebar tab with no pane yet joins the group that holds a tab of the sidebar, a viewer
    /// above an inspector; else it splits off the right of the main graph's group at [`SIDEBAR`].
    pub(crate) fn show_tab(&mut self, tab: TabRef) {
        let focused = self.layout.focused();
        let shown_before = self.layout.group(focused).map(TabGroup::active_tab);
        if self.layout.find_tab(tab).is_some() {
            self.layout.apply(DockOperation::ActivateTab { tab });
        } else {
            match tab.home() {
                TabHome::Graphs => self.open_in_group_of(tab, self.layout.pinned()),
                TabHome::Sidebar => self.open_in_sidebar(tab),
            }
        }
        let group_of = |layout: &DockState<TabRef>, tab| layout.find_tab(tab).map(|at| at.group);
        if let Some(shown) = shown_before
            && group_of(&self.layout, shown) != group_of(&self.layout, tab)
        {
            self.layout.apply(DockOperation::ActivateTab { tab: shown });
        }
    }

    fn open_in_group_of(&mut self, tab: TabRef, beside: TabRef) {
        let group = self
            .layout
            .find_tab(beside)
            .expect("the tab a new one joins is open")
            .group;
        self.layout.apply(DockOperation::FocusGroup { group });
        self.layout.apply(DockOperation::OpenTab { tab });
    }

    /// Open sidebar `tab` beside a tab of its kind, else beside the sidebar's other tabs, else in
    /// a sidebar of its own.
    fn open_in_sidebar(&mut self, tab: TabRef) {
        let pinned = self.layout.pinned();
        let same_kind = |open: &TabRef| {
            matches!(
                (tab, *open),
                (TabRef::Viewer(_), TabRef::Viewer(_))
                    | (TabRef::Inspector(_), TabRef::Inspector(_))
            )
        };
        let beside = self.layout.all_tabs().find(same_kind).or_else(|| {
            self.layout
                .all_tabs()
                .find(|open| open.home() == TabHome::Sidebar)
        });
        let Some(sidebar) = beside else {
            let group = self
                .layout
                .find_tab(pinned)
                .expect("the pinned tab is open")
                .group;
            self.open_in_group_of(tab, pinned);
            self.layout.apply(DockOperation::MoveTab {
                tab,
                to: DockDrop::Split {
                    group,
                    side: SplitSide::Right,
                    size: SIDEBAR,
                },
            });
            return;
        };
        let group = self
            .layout
            .find_tab(sidebar)
            .expect("an open tab is in a group")
            .group;
        // A viewer goes above an inspector, and an inspector below a viewer, sharing the
        // sidebar's height by ratio; two of a kind share a strip.
        let side = match (tab, sidebar) {
            (TabRef::Viewer(_), TabRef::Inspector(_)) => Some(SplitSide::Top),
            (TabRef::Inspector(_), TabRef::Viewer(_)) => Some(SplitSide::Bottom),
            _ => None,
        };
        let can_split = self.layout.can_split(group);
        self.open_in_group_of(tab, sidebar);
        if let Some(side) = side.filter(|_| can_split) {
            self.layout.apply(DockOperation::MoveTab {
                tab,
                to: DockDrop::Split {
                    group,
                    side,
                    size: SplitSize::HALF,
                },
            });
        }
    }

    /// Make `program_id` the active preview and show the viewer that follows it. A program the
    /// document no longer holds as a preview shows nothing.
    pub(crate) fn show_preview(&mut self, program_id: ProgramId) {
        if !self.holds_preview_node(program_id) {
            return;
        }
        self.active_preview = Some(program_id);
        self.show_tab(TabRef::Viewer(ViewTarget::Active));
    }

    /// Open the workspace a new document starts on: the graph, and beside it the viewer over the
    /// inspector, the main graph's pane keeping the focus. As Substance Designer's default.
    /// Refused: the viewer above the graph, Fusion's and Nuke's, which halves the graph's height;
    /// the inspector alone, which leaves the image no place.
    pub(crate) fn open_workspace(&mut self) {
        self.show_tab(TabRef::Viewer(ViewTarget::Active));
        self.show_tab(TabRef::Inspector(InspectTarget::Selection));
    }

    /// Show `compound`'s pane through `through`, open or focus its tab, and make it the active
    /// graph. Navigation: it records nothing. A compound the set no longer holds, or a path that
    /// names no instance of it, enters nothing.
    pub(crate) fn enter(&mut self, compound: CompoundId, through: Option<InstancePath>) {
        let graph = GraphId::Compound(compound);
        let Some(side) = self.sides.get_mut(&compound) else {
            return;
        };
        if through.is_some_and(|path| !shows(&self.graphs, path, graph)) {
            return;
        }
        side.through = through;
        self.layout.apply(DockOperation::OpenTab {
            tab: TabRef::Graph(graph),
        });
        self.active = graph;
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
    /// resolving, and hand the active graph to the main graph when it was `id`.
    ///
    /// # Panics
    /// If the document holds no compound `id`, or a node places it.
    pub(crate) fn remove_compound(&mut self, id: CompoundId) -> (Compound, CompoundSide) {
        let compound = self
            .graphs
            .remove_compound(id)
            .expect("a removed compound is in the set");
        let side = self.sides.remove(&id).expect("each compound has a side");
        if self.active == GraphId::Compound(id) {
            self.active = GraphId::Main;
        }
        self.prune_views(&mut |_| {});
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
        self.prune_views(&mut |_| {});
        (replaced, view)
    }

    /// [`free_name`] among the compounds' names but `except`'s, the one being renamed.
    pub(crate) fn free_compound_name(&self, wanted: &str, except: Option<CompoundId>) -> String {
        free_name(wanted, self.graphs.compounds().len(), |name| {
            self.graphs
                .compounds()
                .any(|(id, compound)| Some(id) != except && compound.decl.name == name)
        })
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
    /// left with no tab, for the status bar to name; `None` when the edit wrote no one graph, one
    /// on screen now, or one the document no longer holds, as a redo of its removal leaves it.
    pub(crate) fn bring_forward(&mut self, touched: Touched) -> Option<GraphId> {
        let Touched::Graph(graph) = touched else {
            return None;
        };
        if !holds_graph(&self.graphs, graph) {
            return None;
        }
        let tab = TabRef::Graph(graph);
        if !self.layout.all_tabs().any(|open| open == tab) {
            return Some(graph);
        }
        self.layout.apply(DockOperation::ActivateTab { tab });
        self.active = graph;
        None
    }

    /// Drop a node of `graph`, its placement and its selection membership, then each tab and
    /// each `through` the removal stopped resolving.
    pub(crate) fn remove_node(&mut self, graph: GraphId, node_id: NodeId) -> DetachedNode {
        let slot = self.slot_mut(graph);
        unplace(slot.view, node_id);
        let record = slot.graph.detach_node(node_id);
        self.prune_views(&mut |_| {});
        record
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
        self.prune_views(&mut |_| {});
    }

    /// [`Self::remove_node`] for a ghost node, which has no viewer and places nothing.
    pub(crate) fn remove_ghost_node(&mut self, graph: GraphId, node_id: NodeId) -> DetachedGhost {
        let slot = self.slot_mut(graph);
        unplace(slot.view, node_id);
        slot.graph.detach_ghost_node(node_id)
    }

    /// Clear each stale `through` and active preview, then close each tab the document stopped
    /// holding, handing `pruned` each change.
    fn prune_views(&mut self, pruned: &mut impl FnMut(DocumentRepair)) {
        if let Some(program_id) = self.active_preview
            && !self.holds_preview_node(program_id)
        {
            self.active_preview = None;
            pruned(DocumentRepair::ActivePreviewCleared { program_id });
        }
        let Self { graphs, sides, .. } = self;
        for (&compound, side) in sides.iter_mut() {
            if let Some(path) = side.through
                && !shows(graphs, path, GraphId::Compound(compound))
            {
                side.through = None;
                pruned(DocumentRepair::ThroughCleared { compound, path });
            }
        }
        let stale: Vec<TabRef> = self
            .layout
            .all_tabs()
            .filter(|&tab| !self.holds_tab(tab))
            .collect();
        // `retain_tabs` rebuilds the whole node tree, so it runs only when there is a tab to
        // close.
        if !stale.is_empty() {
            self.layout.retain_tabs(|tab| !stale.contains(&tab));
        }
        for tab in stale {
            pruned(DocumentRepair::TabClosed { tab });
        }
    }

    /// Whether a tab may be open: `Preferences`, the reference, the following viewer and the
    /// selection's inspector always, a graph's pane while the set holds the graph, a pinned viewer
    /// while its path names a preview node, and a pinned inspector while its graph holds its node
    /// and its `through` names an instance of that graph.
    pub(crate) fn holds_tab(&self, tab: TabRef) -> bool {
        match tab {
            TabRef::Preferences
            | TabRef::Reference
            | TabRef::Viewer(ViewTarget::Active)
            | TabRef::Inspector(InspectTarget::Selection) => true,
            TabRef::Graph(graph) => holds_graph(&self.graphs, graph),
            TabRef::Viewer(ViewTarget::Node(program_id)) => self.holds_preview_node(program_id),
            TabRef::Inspector(InspectTarget::Node { addr, through }) => {
                holds_graph(&self.graphs, addr.graph)
                    && self.graphs.graph(addr.graph).find(addr.node_id).is_some()
                    && through.is_none_or(|path| shows(&self.graphs, path, addr.graph))
            }
        }
    }

    /// Whether `program_id` names a preview node the document holds. Stricter than a graph's
    /// [`Graph::holds`](scenarium::Graph::holds): the preview store holds textures up to 8192²
    /// RGBA8, so a value whose key is not a live preview node releases at the next sweep.
    pub(crate) fn holds_preview_node(&self, program_id: ProgramId) -> bool {
        self.graphs
            .graph_at(program_id.path())
            .is_some_and(|graph| is_preview_node(self.graphs.graph(graph), program_id.node_id()))
    }

    /// The stretch preview node `program_id`'s Display names, or the default where it binds none.
    pub(crate) fn preview_stretch(&self, program_id: ProgramId) -> DisplayStretch {
        let graph = self
            .graphs
            .graph_at(program_id.path())
            .expect("a stored preview's node is in the set");
        let port = InputPort::new(program_id.node_id(), preview_sink::DISPLAY_PORT);
        match self.graphs.graph(graph).wiring().binding(port) {
            Some(Binding::Const(value)) => value
                .as_enum()
                .and_then(|name| name.parse().ok())
                .expect("the const gate holds Display to a stretch's name"),
            Some(Binding::Wire(_)) => unreachable!("Display is const-only"),
            None => DisplayStretch::default(),
        }
    }

    /// Whether Run on Change runs `program_id`: a preview node the document holds, not disabled.
    pub(crate) fn runs_preview(&self, program_id: ProgramId) -> bool {
        self.graphs
            .graph_at(program_id.path())
            .and_then(|graph| self.graphs.graph(graph).find(program_id.node_id()))
            .is_some_and(|node| !node.disabled && node.func_id().is_some_and(preview_sink::is_func))
    }

    /// Make a decoded document consistent with itself and `library`, and report each change:
    /// [`GraphSet::reconcile`] the graphs, give each compound a side and drop each side of none,
    /// repair each view, clear each stale `through`, make the main graph active in place of a
    /// graph the set lacks, and close each tab the document no longer holds. Afterwards
    /// [`Self::validate`] holds, and the graphs compile.
    ///
    /// `manifest` is what the document's file says each func declared at the save; a document
    /// made in memory has an empty one.
    pub(crate) fn reconcile(&mut self, library: &Library, manifest: &Manifest) -> LoadReport {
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
            active,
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
        repair_view(GraphId::Main, main_view, graphs.main(), &mut repairs);
        for (&compound, side) in sides.iter_mut() {
            let graph = GraphId::Compound(compound);
            repair_view(graph, &mut side.view, graphs.graph(graph), &mut repairs);
        }
        if !holds_graph(graphs, *active) {
            repairs.push(DocumentRepair::ActiveReset { graph: *active });
            *active = GraphId::Main;
        }
        self.prune_views(&mut |repair| repairs.push(repair));
        debug_assert!(
            self.validate().is_ok(),
            "a reconciled document is consistent: {:?}",
            self.validate()
        );
        let mut foreign_paths = Vec::new();
        self.for_each_path(|node, path| {
            if PathForm::of(path) == PathForm::Foreign {
                foreign_paths.push(ForeignPath {
                    node,
                    path: path.to_string(),
                });
            }
        });
        LoadReport {
            repairs,
            foreign_paths,
            unknown_types: self.graphs.unknown_types(library),
            refused_entries: Vec::new(),
        }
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
        if !holds_graph(&self.graphs, self.active) {
            return Err(DocumentValidationError::ActiveMissing { graph: self.active });
        }
        for tab in self.layout.all_tabs() {
            if !self.holds_tab(tab) {
                return Err(DocumentValidationError::MissingTab { tab });
            }
        }
        if let Some(program_id) = self.active_preview
            && !self.holds_preview_node(program_id)
        {
            return Err(DocumentValidationError::StaleActivePreview { program_id });
        }
        // A file holds relative paths; memory resolves each where it enters, so a relative one
        // here would be read against the working directory.
        let mut relative = None;
        self.for_each_path(|node, path| {
            if relative.is_none() && PathForm::of(path) == PathForm::Relative {
                relative = Some(DocumentValidationError::RelativePath {
                    node,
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

    /// Visits each path a constant holds in any graph, the ghost nodes' included, with the node
    /// it binds.
    pub(crate) fn for_each_path(&self, mut visit: impl FnMut(NodeAddr, &str)) {
        for (graph, held) in self.graphs.graphs() {
            for (port, value) in held.constants() {
                for path in value.as_fs_paths().into_iter().flatten() {
                    visit(NodeAddr::new(graph, port.node_id), path);
                }
            }
        }
    }

    /// Replace each path a constant holds, the ghost nodes' included, with `map`'s answer where
    /// it gives one.
    pub(crate) fn map_paths(&mut self, mut map: impl FnMut(&str) -> Option<String>) {
        let ids: Vec<GraphId> = self.graphs.graphs().map(|(graph, _)| graph).collect();
        for graph in ids {
            for value in self.graphs.graph_mut(graph).constants_mut() {
                let paths: &mut [String] = match value {
                    ConstValue::FsPath(path) => slice::from_mut(path),
                    ConstValue::FsPaths(paths) => paths,
                    _ => continue,
                };
                for path in paths {
                    if let Some(mapped) = map(path) {
                        *path = mapped;
                    }
                }
            }
        }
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
            layout: new_layout(),
            active: GraphId::Main,
            active_preview: None,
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

/// Repair `view` of `graph` (`held`): reset a bad viewport, drop stale placements, reset
/// non-finite positions, place unplaced nodes at the origin, repair the ties, and drop stale
/// selection entries.
fn repair_view(
    graph: GraphId,
    view: &mut GraphView,
    held: &CoreGraph,
    repairs: &mut Vec<DocumentRepair>,
) {
    let mut push = |repair| repairs.push(DocumentRepair::View { graph, repair });
    if !view.viewport.is_valid() {
        view.viewport = Viewport::default();
        push(ViewRepair::ViewportReset);
    }
    let placements = &mut view.node_placements;
    placements.retain(|&node_id, _| {
        let kept = held.holds(node_id);
        if !kept {
            push(ViewRepair::PlacementDropped { node_id });
        }
        kept
    });
    for (&node_id, placement) in placements.iter_mut() {
        if !placement.pos.is_finite() {
            placement.pos = Vec2::ZERO;
            push(ViewRepair::PosReset { node_id });
        }
    }
    let mut unplaced: Vec<NodeId> = held
        .iter()
        .map(|node| node.node_id)
        .chain(held.ghost_nodes().map(|(node_id, _)| node_id))
        .filter(|node_id| !placements.contains_key(node_id))
        .collect();
    unplaced.sort_unstable();
    for node_id in unplaced {
        placements.insert(node_id, NodePlacement::default());
        push(ViewRepair::Placed { node_id });
    }
    repair_ties(view, held, &mut push);
    let mut selected = mem::take(&mut view.selected);
    selected.retain(|&item| {
        let kept = view.holds(item);
        if !kept {
            push(ViewRepair::SelectionDropped { item });
        }
        kept
    });
    view.selected = selected;
}

/// Drop each route to a wire the graph does not hold, each step to no tie or repeated, and each
/// empty route; then drop each tie no route names, reset non-finite ties to the origin, and free
/// each pinned angle outside `[0, 360)`.
fn repair_ties(view: &mut GraphView, held: &CoreGraph, push: &mut impl FnMut(ViewRepair)) {
    let GraphView { ties, routes, .. } = view;
    routes.retain(|&wire, route| {
        if !wire.is_held_by(held) {
            push(ViewRepair::RouteDropped { wire });
            return false;
        }
        let mut steps: Vec<TieId> = Vec::with_capacity(route.iter().len());
        for &tie in route.iter() {
            if !ties.contains_key(&tie) {
                push(ViewRepair::RouteStepDropped { wire, tie });
            } else if steps.contains(&tie) {
                push(ViewRepair::RouteStepRepeated { wire, tie });
            } else {
                steps.push(tie);
            }
        }
        if steps.is_empty() {
            push(ViewRepair::EmptyRouteDropped { wire });
            return false;
        }
        if steps.len() != route.iter().len() {
            *route = Route::new(steps);
        }
        true
    });
    let routed: BTreeSet<TieId> = routes.values().flatten().copied().collect();
    ties.retain(|&tie, placed| {
        if !routed.contains(&tie) {
            push(ViewRepair::TieDropped { tie });
            return false;
        }
        if !placed.pos.is_finite() {
            placed.pos = Vec2::ZERO;
            push(ViewRepair::TiePosReset { tie });
        }
        if !placed.angle.is_valid() {
            placed.angle = TieAngle::Auto;
            push(ViewRepair::TieAngleFreed { tie });
        }
        true
    });
}

fn is_preview_node(graph: &CoreGraph, node_id: NodeId) -> bool {
    graph
        .find(node_id)
        .and_then(Node::func_id)
        .is_some_and(preview_sink::is_func)
}

/// The sidebar the editor opens beside the graphs: 450 logical px, kept as the window grows.
const SIDEBAR: SplitSize = SplitSize::Fixed {
    half: SplitHalf::Second,
    px: 450.0,
};

/// A fresh dock: one pane showing the main graph, the pinned tab, so the tree is never empty.
fn new_layout() -> DockState<TabRef> {
    DockState::new(TabRef::Graph(GraphId::Main))
}

#[cfg(feature = "internals")]
pub(crate) mod internals;

#[cfg(test)]
mod tests;
