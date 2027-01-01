//! [`Workspace`]: how the window shows the document.
//!
//! # Decisions
//!
//! - **The window has one active graph, which an open tab shows**, the graph of the pane that last
//!   took input: the top bar, the selection's inspector and each shortcut act on
//!   it. Where its last tab goes, a graph on screen takes its place, else the main graph. As VS
//!   Code's active editor, the one that "currently has focus"
//!   ([`window.activeTextEditor`](https://code.visualstudio.com/api/references/vscode-api)).
//!   Refused: the main graph's selection as the one selection; the active graph moved only by an
//!   edit, which leaves the menus on a pane no longer in front; moved by any edit, as a pack or a
//!   library update edits graphs nobody looks at.
//! - **A tab that fills the window yields to any other a person brings into view**, also one in
//!   another pane, where the filled one stays its own pane's front tab. Closing or sizing a pane
//!   beside it brings nothing.

use std::collections::BTreeSet;

use lens::DisplayStretch;
use palantir::{
    DockDrop, DockError, DockLayout, DockOperation, DockState, SplitHalf, SplitSide, SplitSize,
    TabGroup,
};
use scenarium::{GraphId, GraphSet, ProgramId};
use serde::{Deserialize, Serialize, Serializer};

use crate::core::document;
use crate::core::document::error::DocumentValidationError;
use crate::core::document::reconciled::DocumentRepair;
use crate::core::document::tab_ref::{TabHome, TabRef};
use crate::core::document::view_target::ViewTarget;

/// How the window shows the document: saved with it, never undone, and no edit of it.
///
/// Whoever has the document reads it; [`Document::navigate`](crate::core::document::Document::navigate)
/// and what follows a removal write it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Workspace {
    #[serde(serialize_with = "serialize_layout")]
    layout: DockState<TabRef>,
    /// The graph the window's commands act on, one an open tab shows.
    active: GraphId,
    /// The node the following viewer shows, the last one asked for that no viewer was held on;
    /// `None` until one is, and again once its path stops naming a node.
    active_preview: Option<ProgramId>,
    /// The nodes with no Display of their own that viewers show through the auto stretch; one goes
    /// with its node.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    auto_viewed: BTreeSet<ProgramId>,
    /// The tab that has the window to itself, one a pane shows.
    #[serde(skip)]
    filled: Option<TabRef>,
}

/// A workspace's fields as the file holds them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedWorkspace {
    layout: DockLayout<TabRef>,
    active: GraphId,
    active_preview: Option<ProgramId>,
    /// Written only where a node has one.
    #[serde(default)]
    auto_viewed: BTreeSet<ProgramId>,
}

/// A workspace a file gave.
#[derive(Debug)]
pub(super) struct LoadedWorkspace {
    pub(super) workspace: Workspace,
    /// Why the layout the file holds is not the workspace's, which has a new one's.
    pub(super) refused_layout: Option<DockError<TabRef>>,
}

impl SavedWorkspace {
    pub(super) fn load(self) -> LoadedWorkspace {
        let (layout, refused_layout) =
            match DockState::load(self.layout, TabRef::Graph(GraphId::Main)) {
                Ok(layout) => (layout, None),
                Err(error) => (new_layout(), Some(error)),
            };
        LoadedWorkspace {
            workspace: Workspace {
                layout,
                active: self.active,
                active_preview: self.active_preview,
                auto_viewed: self.auto_viewed,
                filled: None,
            },
            refused_layout,
        }
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            layout: new_layout(),
            active: GraphId::Main,
            active_preview: None,
            auto_viewed: BTreeSet::new(),
            filled: None,
        }
    }
}

impl Workspace {
    pub(crate) const fn layout(&self) -> &DockState<TabRef> {
        &self.layout
    }

    pub(crate) const fn active(&self) -> GraphId {
        self.active
    }

    /// The tab that fills the window; `None` while the panes stand.
    pub(crate) const fn filled(&self) -> Option<TabRef> {
        self.filled
    }

    /// The tabs on screen: the one that fills the window, else each pane's.
    pub(crate) fn shown_tabs(&self) -> impl Iterator<Item = TabRef> {
        self.layout
            .active_tabs()
            .filter(|&tab| self.filled.is_none_or(|filled| filled == tab))
    }

    /// The program node a viewer of `target` shows; `None` for the following one while it shows
    /// none.
    pub(crate) const fn shown_in(&self, target: ViewTarget) -> Option<ProgramId> {
        match target {
            ViewTarget::Node(program_id) => Some(program_id),
            ViewTarget::Active => self.active_preview,
        }
    }

    /// Whether a viewer on screen shows `program_id`.
    pub(crate) fn viewed(&self, program_id: ProgramId) -> bool {
        self.nodes_in(self.shown_tabs())
            .any(|shown| shown == program_id)
    }

    /// The program node each open viewer shows, on screen or behind another tab.
    pub(crate) fn viewed_nodes(&self) -> impl Iterator<Item = ProgramId> {
        self.nodes_in(self.layout.all_tabs())
    }

    fn nodes_in(&self, tabs: impl Iterator<Item = TabRef>) -> impl Iterator<Item = ProgramId> {
        tabs.filter_map(|tab| match tab {
            TabRef::Viewer(target) => self.shown_in(target),
            TabRef::Graph(_) | TabRef::Inspector(_) => None,
        })
    }

    /// The stretch the viewers show `program_id` through, a node with no Display of its own.
    pub(super) fn stretch(&self, program_id: ProgramId) -> DisplayStretch {
        if self.auto_viewed.contains(&program_id) {
            DisplayStretch::Auto
        } else {
            DisplayStretch::default()
        }
    }

    pub(super) fn set_stretch(&mut self, program_id: ProgramId, stretch: DisplayStretch) {
        match stretch {
            DisplayStretch::Auto => {
                self.auto_viewed.insert(program_id);
            }
            DisplayStretch::Linear => {
                self.auto_viewed.remove(&program_id);
            }
        }
    }

    /// Make `graph` the active one, where an open tab shows it.
    pub(super) fn activate(&mut self, graph: GraphId) {
        if self.layout.find_tab(TabRef::Graph(graph)).is_some() {
            self.active = graph;
        }
    }

    /// The one way the pane arrangement changes: `change` it, then take the window back from the
    /// tab that fills it where that left its pane's front or `brought`, another one, is in view,
    /// and hand the active graph on where no open tab shows it any more.
    fn rearrange(&mut self, brought: Option<TabRef>, change: impl FnOnce(&mut DockState<TabRef>)) {
        change(&mut self.layout);
        let in_view = |tab| self.layout.active_tabs().any(|shown| shown == tab);
        self.filled = self.filled.filter(|&filled| {
            in_view(filled) && brought.is_none_or(|tab| tab == filled || !in_view(tab))
        });
        if self.layout.find_tab(TabRef::Graph(self.active)).is_none() {
            self.active = self
                .layout
                .active_tabs()
                .find_map(TabRef::graph)
                .unwrap_or(GraphId::Main);
        }
    }

    /// Apply `op`, which brings `brought` into view, then make the graph the focused pane shows
    /// the active one, since a tab picked or a pane focused is input on that pane. A focused pane
    /// that shows no graph leaves the active graph as it was, unless its tab closed.
    pub(super) fn arrange(&mut self, op: DockOperation<TabRef>, brought: Option<TabRef>) {
        self.rearrange(brought, |layout| layout.apply(op));
        let focused = self.layout.focused();
        if let Some(TabRef::Graph(graph)) = self.layout.group(focused).map(TabGroup::active_tab) {
            self.activate(graph);
        }
    }

    /// Give `tab` the whole window, in place of the panes, or give the window back to them. The
    /// arrangement keeps its shape beneath. A tab no pane shows, or one that gains nothing by it
    /// ([`TabRef::fills`]), takes no window.
    pub(super) fn fill(&mut self, tab: Option<TabRef>) {
        self.filled =
            tab.filter(|&tab| tab.fills() && self.layout.active_tabs().any(|shown| shown == tab));
        if let Some(TabRef::Graph(graph)) = self.filled {
            self.activate(graph);
        }
    }

    /// Bring `tab` into view: where it is open, make it its group's visible tab; else open it in
    /// its [`home`](TabRef::home). The group that had the focus keeps its tab and the focus, so
    /// an Inspect pressed on a node leaves that node's pane in front.
    pub(super) fn show(&mut self, tab: TabRef) {
        self.rearrange(Some(tab), |layout| {
            let shown_before = layout.group(layout.focused()).map(TabGroup::active_tab);
            if layout.find_tab(tab).is_some() {
                layout.apply(DockOperation::ActivateTab { tab });
            } else {
                match tab.home() {
                    TabHome::Graphs => open_in_group_of(layout, tab, layout.pinned()),
                    TabHome::Sidebar => open_in_sidebar(layout, tab),
                }
            }
            let group_of = |tab| layout.find_tab(tab).map(|at| at.group);
            if let Some(shown) = shown_before
                && group_of(shown) != group_of(tab)
            {
                layout.apply(DockOperation::ActivateTab { tab: shown });
            }
        });
    }

    /// Turn the open tab that follows into the pinned `tab`, where it stands.
    pub(super) fn pin(&mut self, tab: TabRef) {
        if let Some(follower) = tab.follower() {
            self.turn(follower, tab);
        }
    }

    /// Turn the pinned `tab` back into the one that follows, where it stands. A viewer goes on
    /// showing its node, until another is asked for.
    pub(super) fn unpin(&mut self, tab: TabRef) {
        let Some(follower) = tab.follower() else {
            return;
        };
        if let TabRef::Viewer(ViewTarget::Node(program_id)) = tab
            && self.layout.find_tab(tab).is_some()
        {
            self.active_preview = Some(program_id);
        }
        self.turn(tab, follower);
    }

    /// Put `to` in the place of the open tab `from`: its slot, in front or behind, filling the window
    /// or not, with the focus where it was. A `to` open elsewhere closes, as there is one of each.
    fn turn(&mut self, from: TabRef, to: TabRef) {
        if self.layout.find_tab(from).is_none() {
            return;
        }
        if self.filled == Some(from) {
            self.filled = Some(to);
        }
        self.rearrange(None, |layout| {
            let focused = layout.focused();
            layout.apply(DockOperation::CloseTab { tab: to });
            let at = layout.find_tab(from).expect("another tab closed");
            let front = layout
                .group(at.group)
                .expect("an open tab is in a group")
                .active_tab();
            layout.apply(DockOperation::FocusGroup { group: at.group });
            layout.apply(DockOperation::OpenTab { tab: to });
            layout.apply(DockOperation::MoveTab {
                tab: to,
                to: DockDrop::Join {
                    group: at.group,
                    idx: at.idx,
                },
            });
            layout.apply(DockOperation::CloseTab { tab: from });
            if front != from {
                layout.apply(DockOperation::ActivateTab { tab: front });
            }
            layout.apply(DockOperation::FocusGroup { group: focused });
        });
    }

    /// Bring the viewer held on `program_id` into view, or, with none open, have the following one
    /// show the node and bring that.
    pub(super) fn view_node(&mut self, program_id: ProgramId) {
        let held = TabRef::Viewer(ViewTarget::Node(program_id));
        if self.layout.find_tab(held).is_some() {
            self.show(held);
        } else {
            self.active_preview = Some(program_id);
            self.show(TabRef::Viewer(ViewTarget::Active));
        }
    }

    /// Open or focus `graph`'s tab and make it the active graph. A new tab joins the focused group
    /// where that holds a graph's, else the main graph's. Entered from a tab that filled the
    /// window, it fills it in turn.
    pub(super) fn enter(&mut self, graph: GraphId) {
        let tab = TabRef::Graph(graph);
        self.filled = self.filled.map(|_| tab);
        self.rearrange(Some(tab), |layout| {
            let among_graphs = layout
                .group(layout.focused())
                .is_some_and(|group| group.tabs().iter().any(|open| open.graph().is_some()));
            if among_graphs || layout.find_tab(tab).is_some() {
                layout.apply(DockOperation::OpenTab { tab });
            } else {
                open_in_group_of(layout, tab, layout.pinned());
            }
        });
        self.activate(graph);
    }

    /// Clear the active preview and each stretch of a node `graphs` lost, close each tab they
    /// stopped holding, then hand on an active graph no tab shows. What it changed.
    pub(super) fn prune(&mut self, graphs: &GraphSet) -> Vec<DocumentRepair> {
        let mut repairs = Vec::new();
        if let Some(program_id) = self.stale_preview(graphs) {
            self.active_preview = None;
            repairs.push(DocumentRepair::ActivePreviewCleared { program_id });
        }
        self.auto_viewed.retain(|&program_id| {
            let held = document::holds_node(graphs, program_id);
            if !held {
                repairs.push(DocumentRepair::ViewStretchCleared { program_id });
            }
            held
        });
        let stale: Vec<TabRef> = self.stale_tabs(graphs).collect();
        let prev = self.active;
        // `retain_tabs` rebuilds the whole node tree, so it runs only when there is a tab to
        // close.
        self.rearrange(None, |layout| {
            if !stale.is_empty() {
                layout.retain_tabs(|tab| !stale.contains(&tab));
            }
        });
        repairs.extend(
            stale
                .into_iter()
                .map(|tab| DocumentRepair::TabClosed { tab }),
        );
        if self.active != prev {
            repairs.push(DocumentRepair::ActiveReset { graph: prev });
        }
        repairs
    }

    /// Check what [`Self::prune`] establishes.
    pub(super) fn validate(&self, graphs: &GraphSet) -> Result<(), DocumentValidationError> {
        if self.layout.find_tab(TabRef::Graph(self.active)).is_none() {
            return Err(DocumentValidationError::ActiveMissing { graph: self.active });
        }
        if let Some(tab) = self.stale_tabs(graphs).next() {
            return Err(DocumentValidationError::MissingTab { tab });
        }
        if let Some(program_id) = self.stale_preview(graphs) {
            return Err(DocumentValidationError::StaleActivePreview { program_id });
        }
        let mut stretched = self.auto_viewed.iter().copied();
        if let Some(program_id) = stretched.find(|&id| !document::holds_node(graphs, id)) {
            return Err(DocumentValidationError::StaleViewStretch { program_id });
        }
        Ok(())
    }

    fn stale_preview(&self, graphs: &GraphSet) -> Option<ProgramId> {
        self.active_preview
            .filter(|&program_id| !document::holds_node(graphs, program_id))
    }

    fn stale_tabs(&self, graphs: &GraphSet) -> impl Iterator<Item = TabRef> {
        self.layout
            .all_tabs()
            .filter(|&tab| !document::holds_tab(graphs, tab))
    }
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

fn serialize_layout<S: Serializer>(
    layout: &DockState<TabRef>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    layout.layout().serialize(serializer)
}

fn open_in_group_of(layout: &mut DockState<TabRef>, tab: TabRef, beside: TabRef) {
    let group = layout
        .find_tab(beside)
        .expect("the tab a new one joins is open")
        .group;
    layout.apply(DockOperation::FocusGroup { group });
    layout.apply(DockOperation::OpenTab { tab });
}

/// Open sidebar `tab` beside a tab of its kind, else beside the sidebar's other tabs, a viewer
/// above an inspector, else in a sidebar of its own, split off the right of the main graph's group
/// at [`SIDEBAR`].
fn open_in_sidebar(layout: &mut DockState<TabRef>, tab: TabRef) {
    let pinned = layout.pinned();
    let same_kind = |open: &TabRef| {
        matches!(
            (tab, *open),
            (TabRef::Viewer(_), TabRef::Viewer(_)) | (TabRef::Inspector(_), TabRef::Inspector(_))
        )
    };
    let beside = layout.all_tabs().find(same_kind).or_else(|| {
        layout
            .all_tabs()
            .find(|open| open.home() == TabHome::Sidebar)
    });
    let Some(sidebar) = beside else {
        let group = layout
            .find_tab(pinned)
            .expect("the pinned tab is open")
            .group;
        open_in_group_of(layout, tab, pinned);
        layout.apply(DockOperation::MoveTab {
            tab,
            to: DockDrop::Split {
                group,
                side: SplitSide::Right,
                size: SIDEBAR,
            },
        });
        return;
    };
    let group = layout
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
    let can_split = layout.can_split(group);
    open_in_group_of(layout, tab, sidebar);
    if let Some(side) = side.filter(|_| can_split) {
        layout.apply(DockOperation::MoveTab {
            tab,
            to: DockDrop::Split {
                group,
                side,
                size: SplitSize::HALF,
            },
        });
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use scenarium::{GraphId, ProgramId};

    use crate::core::document::Document;
    use crate::core::document::workspace::Workspace;

    impl Document {
        /// The workspace to write past [`Document::navigate`], for a state no navigation makes.
        pub(crate) const fn workspace_mut(&mut self) -> &mut Workspace {
            &mut self.workspace
        }
    }

    impl Workspace {
        pub(crate) const fn set_active(&mut self, graph: GraphId) {
            self.active = graph;
        }

        pub(crate) const fn set_active_preview(&mut self, node: Option<ProgramId>) {
            self.active_preview = node;
        }
    }
}

#[cfg(test)]
mod tests;
