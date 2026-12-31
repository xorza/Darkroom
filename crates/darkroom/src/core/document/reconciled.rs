//! [`Reconciled`]: what [`Document::reconcile`](crate::core::document::Document::reconcile) changed to
//! make a document consistent with itself and the library.

use std::fmt;
use std::fmt::{Display, Formatter};

use palantir::DockError;
use scenarium::{CompoundId, GraphId, InstancePath, NodeId, ProgramId, Repair, UnknownType};

use crate::core::document::item_id::ItemId;
use crate::core::document::path_holder::PathHolder;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::tie::TieId;
use crate::core::document::wire_key::WireKey;

/// Every change, in the order it was made, and what the document kept but could not read here.
/// Empty for a document that was already consistent.
#[derive(Debug, Default)]
pub(crate) struct Reconciled {
    pub(crate) repairs: Vec<DocumentRepair>,
    pub(crate) foreign_paths: Vec<ForeignPath>,
    /// Each type an interface names that this build's library does not register, kept as
    /// written. Not a change, so it leaves the document clean.
    pub(crate) unknown_types: Vec<UnknownType>,
}

/// A [`scenarium::PathForm::Foreign`] path, which a load and a save keep byte for byte. Not a
/// change, so it leaves the document clean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForeignPath {
    pub(crate) holder: PathHolder,
    pub(crate) path: String,
}

/// One change a load made.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DocumentRepair {
    /// A pane layout palantir refuses, in place of which the document has a new one's.
    LayoutReset {
        error: DockError<TabRef>,
    },
    /// A change to one graph: its wiring, a ghost node attached or a node kept as one.
    Graph {
        graph: GraphId,
        repair: Repair,
    },
    View {
        graph: GraphId,
        repair: ViewRepair,
    },
    /// A compound with no side, given one.
    SideAdded {
        compound: CompoundId,
    },
    SideDropped {
        compound: CompoundId,
    },
    /// A `through` that names no instance of its compound, cleared.
    ThroughCleared {
        compound: CompoundId,
        path: InstancePath,
    },
    /// The active graph `graph` had no open tab, and another took its place.
    ActiveReset {
        graph: GraphId,
    },
    ActivePreviewCleared {
        program_id: ProgramId,
    },
    ViewStretchCleared {
        program_id: ProgramId,
    },
    /// A tab on a graph, preview node or pinned inspector's node the document does not hold.
    TabClosed {
        tab: TabRef,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ViewRepair {
    ViewportReset,
    PlacementDropped { node_id: NodeId },
    PosReset { node_id: NodeId },
    Placed { node_id: NodeId },
    RouteDropped { wire: WireKey },
    RouteStepDropped { wire: WireKey, tie: TieId },
    RouteStepRepeated { wire: WireKey, tie: TieId },
    EmptyRouteDropped { wire: WireKey },
    TieDropped { tie: TieId },
    TiePosReset { tie: TieId },
    TieAngleFreed { tie: TieId },
    SelectionDropped { item: ItemId },
}

impl Reconciled {
    pub(crate) const fn is_empty(&self) -> bool {
        self.repairs.is_empty() && self.foreign_paths.is_empty() && self.unknown_types.is_empty()
    }
}

impl DocumentRepair {
    /// Whether this keeps a node, a wire or a value as a ghost, which the status line counts
    /// apart from the repairs.
    pub(crate) const fn ghosts(&self) -> bool {
        match self {
            Self::Graph { repair, .. } => repair.ghosts(),
            _ => false,
        }
    }
}

impl Display for DocumentRepair {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::LayoutReset { error } => write!(f, "reset the panes: {error}"),
            Self::Graph {
                graph: GraphId::Main,
                repair,
            } => repair.fmt(f),
            Self::Graph {
                graph: GraphId::Compound(id),
                repair,
            } => write!(f, "in compound {id:?}, {repair}"),
            Self::View {
                graph: GraphId::Main,
                repair,
            } => repair.fmt(f),
            Self::View {
                graph: GraphId::Compound(id),
                repair,
            } => write!(f, "in the view of compound {id:?}, {repair}"),
            Self::SideAdded { compound } => {
                write!(
                    f,
                    "placed the nodes of compound {compound:?} at the origin: it had no view"
                )
            }
            Self::SideDropped { compound } => {
                write!(
                    f,
                    "removed the view of {compound:?}, which names no compound"
                )
            }
            Self::ThroughCleared { compound, path } => {
                write!(
                    f,
                    "showed compound {compound:?} through no instance: {path:?} names none of it"
                )
            }
            Self::ActiveReset { graph } => {
                write!(f, "made another graph active: no open tab shows {graph:?}")
            }
            Self::ActivePreviewCleared { program_id } => {
                write!(
                    f,
                    "cleared what the viewer shows: {program_id:?} names no node"
                )
            }
            Self::ViewStretchCleared { program_id } => {
                write!(
                    f,
                    "cleared a viewer's stretch: {program_id:?} names no node"
                )
            }
            Self::TabClosed { tab } => {
                write!(
                    f,
                    "closed the tab {tab:?}: the document does not hold what it shows"
                )
            }
        }
    }
}

impl Display for ViewRepair {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::ViewportReset => f.write_str("reset the viewport"),
            Self::PlacementDropped { node_id } => {
                write!(
                    f,
                    "removed the placement of {node_id:?}, which names no node"
                )
            }
            Self::PosReset { node_id } => {
                write!(
                    f,
                    "moved {node_id:?} to the origin: its position is not finite"
                )
            }
            Self::Placed { node_id } => {
                write!(f, "placed {node_id:?} at the origin: it had no placement")
            }
            Self::RouteDropped { wire } => {
                write!(f, "removed the route of {wire:?}, which names no wire")
            }
            Self::RouteStepDropped { wire, tie } => {
                write!(
                    f,
                    "removed {tie:?} from the route of {wire:?}: it names no tie"
                )
            }
            Self::RouteStepRepeated { wire, tie } => {
                write!(f, "removed a repeat of {tie:?} from the route of {wire:?}")
            }
            Self::EmptyRouteDropped { wire } => {
                write!(f, "removed the route of {wire:?}: it names no tie")
            }
            Self::TieDropped { tie } => {
                write!(f, "removed the tie {tie:?}, which holds no wire")
            }
            Self::TiePosReset { tie } => {
                write!(
                    f,
                    "moved the tie {tie:?} to the origin: its position is not finite"
                )
            }
            Self::TieAngleFreed { tie } => {
                write!(
                    f,
                    "freed the angle of the tie {tie:?}: it is not in [0, 360)"
                )
            }
            Self::SelectionDropped { item } => {
                write!(
                    f,
                    "removed {item:?} from the selection: the view does not hold it"
                )
            }
        }
    }
}
