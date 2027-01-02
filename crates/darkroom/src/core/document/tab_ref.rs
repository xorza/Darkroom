//! [`TabRef`]: what an editor tab shows, and where it opens.
//!
//! - **A tab has a home.** A graph opens among the graphs; a viewer and an inspector in a
//!   sidebar at their right, so the graph they serve stays in view, as Substance Designer docks its 2D View and its Properties beside its graph
//!   ([interface](https://helpx.adobe.com/substance-3d-designer/using/interface-overview.html)).
//!   Refused: every tab in the focused group, which covered the graph with its own viewer.
//! - **A pin turns the tab it is pressed in, and moves nothing.** The following viewer becomes the one
//!   held on its node, in its place and at its framing, as an inspector keeps its scroll, and the next
//!   node asked for opens a new following one, as VS Code keeps a preview tab
//!   ([preview mode](https://code.visualstudio.com/docs/editing/getting-started/userinterface#_preview-mode)).
//!   The pin in its tab turns it back. There is one tab of each, so a twin elsewhere closes. Refused: a
//!   second tab in front of the first, which left the view a person had framed.
//! - **A node asked for shows in the viewer held on it, where one is open**, at the framing it was
//!   held for, and the following viewer stays on its node. As VS Code goes to the tab a file is open
//!   in, within a group. Refused: the following viewer for every node, which put a copy of the
//!   picture in front of the held one.

use scenarium::{GraphId, GraphSet};
use serde::{Deserialize, Serialize};

use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::view_target::ViewTarget;

/// What an editor tab shows: a graph or a non-graph view. Persisted with the document; not
/// undoable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum TabRef {
    Graph(GraphId),
    /// A full-resolution viewer of a node's picture. The file holds the tab and no picture: a
    /// restored one shows what the next run gives it. A pinned one is pruned when its path stops
    /// naming a node.
    Viewer(ViewTarget),
    /// A node's status, inputs, outputs and log. Content is runtime-only; a pinned one is pruned
    /// with its node.
    Inspector(InspectTarget),
}

impl TabRef {
    /// Whether the tab may be open over `graphs`: the following viewer and the selection's
    /// inspector always, a graph's pane while the set holds the graph, a pinned viewer while its
    /// path names a node, and a pinned inspector while its graph holds its node and its `through`
    /// names an instance of that graph.
    pub(crate) fn held_by(self, graphs: &GraphSet) -> bool {
        match self {
            Self::Viewer(ViewTarget::Active) | Self::Inspector(InspectTarget::Selection) => true,
            Self::Graph(graph) => graphs.holds(graph),
            Self::Viewer(ViewTarget::Node(program_id)) => graphs.node_at(program_id).is_some(),
            Self::Inspector(InspectTarget::Node { addr, through }) => {
                graphs.holds(addr.graph)
                    && graphs.graph(addr.graph).find(addr.node_id).is_some()
                    && through.is_none_or(|path| graphs.expands_to(path, addr.graph))
            }
        }
    }

    pub(crate) const fn graph(self) -> Option<GraphId> {
        match self {
            Self::Graph(graph) => Some(graph),
            Self::Viewer(_) | Self::Inspector(_) => None,
        }
    }

    /// Whether the tab gains by the whole window: a picture and a graph do.
    pub(crate) const fn fills(self) -> bool {
        match self {
            Self::Graph(_) | Self::Viewer(_) => true,
            Self::Inspector(_) => false,
        }
    }

    /// The tab a pinned one was, and is again once unpinned: the viewer or the inspector that
    /// follows. `None` for a tab that is not pinned.
    pub(crate) const fn follower(self) -> Option<Self> {
        match self {
            Self::Viewer(ViewTarget::Node(_)) => Some(PaneKind::Viewer.tab()),
            Self::Inspector(InspectTarget::Node { .. }) => Some(PaneKind::Inspector.tab()),
            Self::Graph(_)
            | Self::Viewer(ViewTarget::Active)
            | Self::Inspector(InspectTarget::Selection) => None,
        }
    }

    /// The pane of the sidebar the tab is; `None` for a graph's, which opens among the graphs.
    pub(crate) const fn pane(self) -> Option<PaneKind> {
        match self {
            Self::Graph(_) => None,
            Self::Viewer(_) => Some(PaneKind::Viewer),
            Self::Inspector(_) => Some(PaneKind::Inspector),
        }
    }
}

/// A pane of the sidebar, which a menu shows by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PaneKind {
    Viewer,
    Inspector,
}

impl PaneKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Viewer => "Viewer",
            Self::Inspector => "Inspector",
        }
    }

    /// The one tab of the kind that follows: the shown preview's viewer, the selection's inspector.
    pub(crate) const fn tab(self) -> TabRef {
        match self {
            Self::Viewer => TabRef::Viewer(ViewTarget::Active),
            Self::Inspector => TabRef::Inspector(InspectTarget::Selection),
        }
    }
}
