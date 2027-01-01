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

use scenarium::GraphId;
use serde::{Deserialize, Serialize};

use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::view_target::ViewTarget;

/// What an editor tab shows: a graph or a non-graph view. Persisted with the document; not
/// undoable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum TabRef {
    Graph(GraphId),
    /// A full-resolution viewer of a preview's runtime image. Content is runtime-only
    /// (`crate::gui::pane::image_viewer`): a restored tab pulls the current value from `WorkerRecord`
    /// when drawn. A pinned one is pruned when its path stops naming a preview.
    Viewer(ViewTarget),
    /// A node's status, inputs, outputs and log. Content is runtime-only; a pinned one is pruned
    /// with its node.
    Inspector(InspectTarget),
}

impl TabRef {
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
            Self::Viewer(ViewTarget::Node(_)) => Some(Self::Viewer(ViewTarget::Active)),
            Self::Inspector(InspectTarget::Node { .. }) => {
                Some(Self::Inspector(InspectTarget::Selection))
            }
            Self::Graph(_)
            | Self::Viewer(ViewTarget::Active)
            | Self::Inspector(InspectTarget::Selection) => None,
        }
    }

    pub(crate) const fn home(self) -> TabHome {
        match self {
            Self::Viewer(_) | Self::Inspector(_) => TabHome::Sidebar,
            Self::Graph(_) => TabHome::Graphs,
        }
    }
}

/// Where a tab opens when no pane shows it yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabHome {
    /// In the group that holds the main graph's tab.
    Graphs,
    /// Beside the graphs, at their right.
    Sidebar,
}
