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
//! - **The window has one active graph, which an open tab shows**, the graph of the pane that last
//!   took input: the top bar, the selection's inspector and each shortcut act on
//!   it. Where its last tab goes, a graph on screen takes its place, else the main graph. As VS
//!   Code's active editor, the one that "currently has focus"
//!   ([`window.activeTextEditor`](https://code.visualstudio.com/api/references/vscode-api)).
//!   Refused: the main graph's selection as the one selection; the active graph moved only by an
//!   edit, which leaves the menus on a pane no longer in front; moved by any edit, as a pack or a
//!   library update edits graphs nobody looks at.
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
pub(crate) mod free_name;
pub(crate) mod graph_revision;
pub(crate) mod graph_view;
pub(crate) mod inspect_target;
pub(crate) mod item_id;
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

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use common::IntrospectEnum;
use lens::DisplayStretch;
use palantir::{DockDrop, DockOperation, DockState, SplitHalf, SplitSide, SplitSize, TabGroup};
use scenarium::{
    Compound, CompoundId, ConstValue, DetachedGhost, DetachedNode, Func, FuncId,
    Graph as CoreGraph, GraphId, GraphSet, InputPort, InstancePath, Library, Manifest, Node,
    NodeAddr, NodeId, PathForm, ProgramId,
};
use serde::Serialize;

use crate::core::document::compound_side::{CompoundSide, ReadOnly};
use crate::core::document::error::DocumentValidationError;
use crate::core::document::free_name::free_name;
use crate::core::document::graph_view::GraphView;
use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::item_id::ItemId;
use crate::core::document::path_holder::PathHolder;
use crate::core::document::reconciled::{DocumentRepair, ForeignPath, Reconciled};
use crate::core::document::sync_state::{DefinitionDigest, OwnUntouched, UntouchedDigests};
use crate::core::document::tab_ref::{TabHome, TabRef};
use crate::core::document::touched::Touched;
use crate::core::document::view_target::ViewTarget;
use crate::core::preview_func;

/// The thing being edited: its graphs and ghost nodes, the editor's view of each, and the pane
/// layout showing them.
///
/// One read from a file is a [`ReadDocument`](read_document::ReadDocument) until it is made
/// consistent, by [`Self::reconcile`] at load; every edit after keeps it so.
///
/// The fields but `active` are public so a caller can borrow several at once; accessor methods would
/// each borrow the whole `Document`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Document {
    /// Each graph holds only nodes its scope resolves, and keeps the rest as ghost nodes.
    pub(crate) graphs: GraphSet,
    /// Places every node and every ghost node of the main graph.
    pub(crate) main_view: GraphView,
    /// One per compound of `graphs`.
    pub(crate) sides: BTreeMap<CompoundId, CompoundSide>,
    /// The pane arrangement. Mutated only through a `DockOperation`, none of which is undoable.
    #[serde(serialize_with = "read_document::serialize_layout")]
    pub(crate) layout: DockState<TabRef>,
    /// The graph the window's commands act on, one an open tab shows. View state, not undoable.
    /// [`Self::activate`] and [`Self::settle_active`] alone write it.
    active: GraphId,
    /// The node the following viewer shows, the one last asked for. View state, saved and not
    /// undoable; `None` until one is, and again once its path stops naming a node.
    pub(crate) active_preview: Option<ProgramId>,
    /// The nodes with no Display of their own that viewers show through the auto stretch. View
    /// state, saved and not undoable; one goes with its node.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    auto_viewed: BTreeSet<ProgramId>,
    /// The tab [`Self::fill`] gave the window to. View state, neither saved nor undoable.
    #[serde(skip)]
    filled: Option<TabRef>,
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
            auto_viewed: BTreeSet::new(),
            filled: None,
        }
    }
}

impl Document {
    pub(crate) const fn active(&self) -> GraphId {
        self.active
    }

    /// Make `graph` the active one, where an open tab shows it.
    pub(crate) fn activate(&mut self, graph: GraphId) {
        if self.layout.find_tab(TabRef::Graph(graph)).is_some() {
            self.active = graph;
        }
    }

    /// Hand the active graph on where no open tab shows it any more: to a graph on screen, else to
    /// the main graph, whose tab never closes.
    fn settle_active(&mut self) {
        if self.layout.find_tab(TabRef::Graph(self.active)).is_none() {
            self.active = self
                .layout
                .active_tabs()
                .find_map(TabRef::graph)
                .unwrap_or(GraphId::Main);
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

    /// Apply a change of the pane arrangement, then make the graph the focused pane shows the
    /// active one, since a tab picked or a pane focused is input on that pane. A focused pane
    /// that shows no graph leaves the active graph as it was, unless its tab closed.
    pub(crate) fn apply_view(&mut self, op: DockOperation<TabRef>) {
        self.layout.apply(op);
        let focused = self.layout.focused();
        if let Some(TabRef::Graph(graph)) = self.layout.group(focused).map(TabGroup::active_tab) {
            self.activate(graph);
        }
        self.settle_active();
        self.filled = self.filled();
    }

    /// Give `tab` the whole window, in place of the panes, or give the window back to them. The
    /// arrangement keeps its shape beneath. A tab no pane shows, or one that gains nothing by it
    /// ([`TabRef::fills`]), takes no window. What brings another tab into view gives it back.
    pub(crate) fn fill(&mut self, tab: Option<TabRef>) {
        self.filled = tab.filter(|tab| tab.fills());
        self.filled = self.filled();
        if let Some(TabRef::Graph(graph)) = self.filled {
            self.activate(graph);
        }
    }

    /// The tab that fills the window; `None` while the panes stand.
    pub(crate) fn filled(&self) -> Option<TabRef> {
        self.filled
            .filter(|&filled| self.layout.active_tabs().any(|tab| tab == filled))
    }

    /// The tabs on screen: the one that fills the window, else each pane's.
    pub(crate) fn shown_tabs(&self) -> impl Iterator<Item = TabRef> {
        let filled = self.filled();
        self.layout
            .active_tabs()
            .filter(move |&tab| filled.is_none_or(|filled| filled == tab))
    }

    /// Bring `tab` into view: where it is open, make it its group's visible tab; else open it in
    /// its [`home`](TabRef::home). The group that had the focus keeps its tab and the focus, so
    /// an Inspect pressed on a node leaves that node's pane in front.
    ///
    /// A sidebar tab with no pane yet joins the group that holds a tab of the sidebar, a viewer
    /// above an inspector; else it splits off the right of the main graph's group at [`SIDEBAR`].
    pub(crate) fn show_tab(&mut self, tab: TabRef) {
        self.filled = self.filled.filter(|&filled| filled == tab);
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

    /// Make `program_id` the node the following viewer shows, and show that viewer. A node the
    /// document no longer holds shows nothing.
    pub(crate) fn view_node(&mut self, program_id: ProgramId) {
        if !self.holds_node(program_id) {
            return;
        }
        self.active_preview = Some(program_id);
        self.show_tab(TabRef::Viewer(ViewTarget::Active));
    }

    /// The program node a viewer of `target` shows; `None` for the following one while it shows
    /// none.
    pub(crate) const fn shown_in(&self, target: ViewTarget) -> Option<ProgramId> {
        match target {
            ViewTarget::Node(program_id) => Some(program_id),
            ViewTarget::Active => self.active_preview,
        }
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
    /// graph. A new tab joins the focused group where that holds a graph's, else the main graph's.
    /// Navigation: it records nothing. A compound the set no longer holds, or a path that names no
    /// instance of it, enters nothing.
    pub(crate) fn enter(&mut self, compound: CompoundId, through: Option<InstancePath>) {
        let graph = GraphId::Compound(compound);
        let Some(side) = self.sides.get_mut(&compound) else {
            return;
        };
        if through.is_some_and(|path| !shows(&self.graphs, path, graph)) {
            return;
        }
        side.through = through;
        let tab = TabRef::Graph(graph);
        let among_graphs = self
            .layout
            .group(self.layout.focused())
            .is_some_and(|group| group.tabs().iter().any(|open| open.graph().is_some()));
        if among_graphs || self.layout.find_tab(tab).is_some() {
            self.layout.apply(DockOperation::OpenTab { tab });
        } else {
            self.open_in_group_of(tab, self.layout.pinned());
        }
        self.activate(graph);
        // Entered from a graph that filled the window, it fills it in turn.
        self.filled = self.filled.map(|_| tab);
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
        if !self.layout.all_tabs().any(|open| open == tab) {
            return Some(graph);
        }
        self.filled = self.filled.filter(|&filled| filled == tab);
        self.layout.apply(DockOperation::ActivateTab { tab });
        self.activate(graph);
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
        self.prune_views(&mut |_| {});
    }

    /// [`Self::detach_node`] for a ghost node.
    pub(crate) fn detach_ghost_node(&mut self, graph: GraphId, node_id: NodeId) -> DetachedGhost {
        let slot = self.slot_mut(graph);
        unplace(slot.view, node_id);
        slot.graph.detach_ghost_node(node_id)
    }

    /// Clear each stale `through` and active preview, close each tab the document stopped holding,
    /// then hand on an active graph no tab shows, handing `pruned` each change.
    pub(crate) fn prune_views(&mut self, pruned: &mut impl FnMut(DocumentRepair)) {
        if let Some(program_id) = self.active_preview
            && !self.holds_node(program_id)
        {
            self.active_preview = None;
            pruned(DocumentRepair::ActivePreviewCleared { program_id });
        }
        let gone: Vec<ProgramId> = self.unheld_auto_viewed().collect();
        for program_id in gone {
            self.auto_viewed.remove(&program_id);
            pruned(DocumentRepair::ViewStretchCleared { program_id });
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
        self.filled = self.filled();
        let prev = self.active;
        self.settle_active();
        if self.active != prev {
            pruned(DocumentRepair::ActiveReset { graph: prev });
        }
    }

    /// Whether a tab may be open: `Preferences`, the reference, the following viewer and the
    /// selection's inspector always, a graph's pane while the set holds the graph, a pinned viewer
    /// while its path names a node, and a pinned inspector while its graph holds its node
    /// and its `through` names an instance of that graph.
    pub(crate) fn holds_tab(&self, tab: TabRef) -> bool {
        match tab {
            TabRef::Preferences
            | TabRef::Reference
            | TabRef::Viewer(ViewTarget::Active)
            | TabRef::Inspector(InspectTarget::Selection) => true,
            TabRef::Graph(graph) => holds_graph(&self.graphs, graph),
            TabRef::Viewer(ViewTarget::Node(program_id)) => self.holds_node(program_id),
            TabRef::Inspector(InspectTarget::Node { addr, through }) => {
                holds_graph(&self.graphs, addr.graph)
                    && self.graphs.graph(addr.graph).find(addr.node_id).is_some()
                    && through.is_none_or(|path| shows(&self.graphs, path, addr.graph))
            }
        }
    }

    /// Whether a viewer on screen shows `program_id`.
    pub(crate) fn viewed(&self, program_id: ProgramId) -> bool {
        self.shown_tabs().any(|tab| match tab {
            TabRef::Viewer(ViewTarget::Node(shown)) => shown == program_id,
            TabRef::Viewer(ViewTarget::Active) => self.active_preview == Some(program_id),
            TabRef::Preferences | TabRef::Reference | TabRef::Graph(_) | TabRef::Inspector(_) => {
                false
            }
        })
    }

    /// The program node each open viewer shows, on screen or behind another tab.
    pub(crate) fn viewed_nodes(&self) -> impl Iterator<Item = ProgramId> {
        self.layout.all_tabs().filter_map(|tab| match tab {
            TabRef::Viewer(target) => self.shown_in(target),
            TabRef::Preferences | TabRef::Reference | TabRef::Graph(_) | TabRef::Inspector(_) => {
                None
            }
        })
    }

    /// Whether the document shows `program_id`'s value: a preview node on its card, any other
    /// while a viewer is open on it. Stricter than [`Self::holds_node`]: the preview store holds
    /// textures as large as the device takes, so a value no one can look at releases at the next
    /// sweep.
    pub(crate) fn shows_value(&self, program_id: ProgramId) -> bool {
        self.holds_preview_node(program_id)
            || self.holds_node(program_id) && self.viewed_nodes().any(|shown| shown == program_id)
    }

    /// Whether `program_id` names a node the document holds, a ghost node not among them.
    pub(crate) fn holds_node(&self, program_id: ProgramId) -> bool {
        self.graphs
            .graph_at(program_id.path())
            .is_some_and(|graph| {
                let graph = self.graphs.graph(graph);
                graph.find(program_id.node_id()).is_some()
            })
    }

    /// Whether `program_id` names a preview node the document holds.
    pub(crate) fn holds_preview_node(&self, program_id: ProgramId) -> bool {
        self.graphs
            .graph_at(program_id.path())
            .is_some_and(|graph| is_preview_node(self.graphs.graph(graph), program_id.node_id()))
    }

    /// The func program node `id` runs now; `None` for a path an edit broke, a ghost node or a
    /// node with no body.
    pub(crate) fn program_func(&self, library: &Library, id: ProgramId) -> Option<FuncId> {
        let graph = self.graphs.graph_at(id.path())?;
        let node = self.graphs.graph(graph).find(id.node_id())?;
        let decl = self.graphs.scope(library, graph).decl(node);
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
    /// one; and for any other node what [`Self::set_view_stretch`] kept.
    pub(crate) fn preview_stretch(&self, program_id: ProgramId) -> DisplayStretch {
        if !self.holds_preview_node(program_id) {
            return if self.auto_viewed.contains(&program_id) {
                DisplayStretch::Auto
            } else {
                DisplayStretch::default()
            };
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

    /// Have the viewers show `program_id`, a node with no Display of its own, through `stretch`. A
    /// node the document no longer holds keeps none.
    pub(crate) fn set_view_stretch(&mut self, program_id: ProgramId, stretch: DisplayStretch) {
        match stretch {
            DisplayStretch::Auto if self.holds_node(program_id) => {
                self.auto_viewed.insert(program_id);
            }
            DisplayStretch::Auto | DisplayStretch::Linear => {
                self.auto_viewed.remove(&program_id);
            }
        }
    }

    fn unheld_auto_viewed(&self) -> impl Iterator<Item = ProgramId> {
        self.auto_viewed
            .iter()
            .copied()
            .filter(|&program_id| !self.holds_node(program_id))
    }

    /// Whether Run on Change runs `program_id`: a live preview node the document holds.
    pub(crate) fn runs_preview(&self, program_id: ProgramId) -> bool {
        self.graphs
            .graph_at(program_id.path())
            .and_then(|graph| self.graphs.graph(graph).find(program_id.node_id()))
            .is_some_and(is_live_preview)
    }

    /// Whether any graph of the set holds a live preview node, placed or not: with none,
    /// [`Self::runs_preview`] is false for every program node.
    pub(crate) fn has_live_preview(&self) -> bool {
        self.graphs
            .graphs()
            .any(|(_, graph)| graph.iter().any(|found| is_live_preview(&found)))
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
        self.prune_views(&mut |repair| repairs.push(repair));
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
            let Some(synced) = &side.synced else {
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
        let synced = side.synced.as_mut();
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
        if self.layout.find_tab(TabRef::Graph(self.active)).is_none() {
            return Err(DocumentValidationError::ActiveMissing { graph: self.active });
        }
        for tab in self.layout.all_tabs() {
            if !self.holds_tab(tab) {
                return Err(DocumentValidationError::MissingTab { tab });
            }
        }
        if let Some(program_id) = self.active_preview
            && !self.holds_node(program_id)
        {
            return Err(DocumentValidationError::StaleActivePreview { program_id });
        }
        if let Some(program_id) = self.unheld_auto_viewed().next() {
            return Err(DocumentValidationError::StaleViewStretch { program_id });
        }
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
            layout: new_layout(),
            active: GraphId::Main,
            active_preview: None,
            auto_viewed: BTreeSet::new(),
            filled: None,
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

fn is_preview_node(graph: &CoreGraph, node_id: NodeId) -> bool {
    graph
        .find(node_id)
        .and_then(Node::func_id)
        .is_some_and(preview_func::is_func)
}

/// A preview node that is not disabled.
fn is_live_preview(node: &Node) -> bool {
    !node.disabled && node.func_id().is_some_and(preview_func::is_func)
}

/// The sidebar the editor opens beside the graphs: 520 logical px, kept as the window grows.
const SIDEBAR: SplitSize = SplitSize::Fixed {
    half: SplitHalf::Second,
    px: 520.0,
};

/// A fresh dock: one pane showing the main graph, the pinned tab, so the tree is never empty.
fn new_layout() -> DockState<TabRef> {
    DockState::new(TabRef::Graph(GraphId::Main))
}

#[cfg(feature = "internals")]
pub(crate) mod internals;

#[cfg(test)]
mod tests;
