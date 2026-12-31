//! One request a frontend raises against the open document.

use scenarium::GraphId;

use crate::core::document::navigation::Navigation;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;

/// A request the document applies itself: an edit of its graphs, or a move of what the window
/// shows of them.
///
///   - [`Graph`](Self::Graph): validated, applied, and recorded as an undo step, of the held
///     gesture `gesture` names if any; flips the unsaved flag.
///   - [`Cancel`](Self::Cancel): Esc on a held gesture; its open entry is reverted and dropped,
///     then `otherwise` applies as an edit of its own, a no-op unless an edit in between split
///     the entry.
///   - [`Compound`](Self::Compound): an edit of the set of graphs, recorded in the same entry as
///     the graph edits around it.
///   - [`Plan`](Self::Plan): edits that hold only together, recorded as the graph edits around
///     them, or none of them where the document refuses one.
///   - [`Navigate`](Self::Navigate): applied in place, recording and dirtying nothing, so Ctrl+Z
///     walks past a tab switch to the last graph edit.
#[derive(Debug)]
pub(crate) enum DocumentRequest {
    Graph {
        graph: GraphId,
        intent: GraphIntent,
        /// The held gesture whose undo entry the edit joins.
        gesture: Option<GestureId>,
    },
    Cancel {
        gesture: GestureId,
        graph: GraphId,
        otherwise: GraphIntent,
    },
    Compound(CompoundIntent),
    Plan {
        /// The graph whose pane raised it.
        graph: GraphId,
        plan: Plan,
    },
    Navigate(Navigation),
}

impl DocumentRequest {
    /// An edit of `graph` outside any gesture.
    pub(crate) const fn edit(graph: GraphId, intent: GraphIntent) -> Self {
        Self::Graph {
            graph,
            intent,
            gesture: None,
        }
    }

    /// The graph whose pane raised it, for an edit or a move of its camera.
    pub(crate) const fn graph(&self) -> Option<GraphId> {
        match self {
            Self::Graph { graph, .. }
            | Self::Cancel { graph, .. }
            | Self::Plan { graph, .. }
            | Self::Navigate(Navigation::SetViewport { graph, .. }) => Some(*graph),
            Self::Compound(_) | Self::Navigate(_) => None,
        }
    }
}
