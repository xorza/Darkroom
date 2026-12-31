//! One request a frontend raises against the open document.

use lens::DisplayStretch;
use palantir::DockOperation;
use scenarium::{CompoundId, GraphId, InstancePath, ProgramId};

use crate::core::document::tab_ref::TabRef;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;

/// A request the document applies itself: an edit of one of its graphs, or of the pane
/// arrangement.
///
///   - [`Graph`](Self::Graph): validated, applied, and recorded as an undo step, of the held
///     gesture `gesture` names if any; flips the unsaved flag.
///   - [`Cancel`](Self::Cancel): Esc on a held gesture; its open entry is reverted and dropped,
///     then `otherwise` applies as an edit of its own, a no-op unless an edit in between split
///     the entry.
///   - [`View`](Self::View): applied in place, recording and dirtying nothing, so Ctrl+Z walks
///     past a tab switch to the last graph edit.
///   - [`Compound`](Self::Compound): an edit of the set of graphs, recorded in the same entry as
///     the graph edits around it.
///   - [`Plan`](Self::Plan): edits that hold only together, recorded as the graph edits around
///     them, or none of them where the document refuses one.
///   - [`Enter`](Self::Enter): navigation into a compound's pane through `through`.
///   - [`Show`](Self::Show): navigation; see
///     [`Document::show_tab`](crate::core::document::Document::show_tab).
///   - [`ViewNode`](Self::ViewNode): navigation, showing a node in the viewer that follows.
///   - [`Fill`](Self::Fill): navigation, giving one tab the whole window, or giving it back; see
///     [`Document::fill`](crate::core::document::Document::fill).
///   - [`StretchView`](Self::StretchView): view state, how the viewers show a node with no Display
///     of its own.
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
    View(DockOperation<TabRef>),
    Compound(CompoundIntent),
    Plan {
        /// The graph whose pane raised it.
        graph: GraphId,
        plan: Plan,
    },
    Enter {
        compound: CompoundId,
        through: Option<InstancePath>,
    },
    Show(TabRef),
    ViewNode(ProgramId),
    Fill(Option<TabRef>),
    StretchView {
        program_id: ProgramId,
        stretch: DisplayStretch,
    },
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

    /// The graph whose pane raised it, for an edit.
    pub(crate) const fn graph(&self) -> Option<GraphId> {
        match self {
            Self::Graph { graph, .. } | Self::Cancel { graph, .. } | Self::Plan { graph, .. } => {
                Some(*graph)
            }
            Self::View(_)
            | Self::Compound(_)
            | Self::Enter { .. }
            | Self::Show(_)
            | Self::ViewNode(_)
            | Self::Fill(_)
            | Self::StretchView { .. } => None,
        }
    }
}
