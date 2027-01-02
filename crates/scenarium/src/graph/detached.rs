//! The records a removal leaves behind, enough to put back exactly what was taken out, or to put it
//! back changed, as a remap moves a node's wiring.
//!
//! A [`DetachedNode`] carries a removed node with all the wiring that touched it, live and ghost.
//! A [`DetachedGhost`] is the same for a ghost node, which holds no live wiring.

use crate::graph::ghost_node::GhostNode;
use crate::graph::ghost_wiring::GhostWiring;
use crate::graph::node::Node;
use crate::graph::wiring::Wiring;
use crate::identity::NodeId;

/// A node taken out of a graph, with every binding, subscription and ghost that touched it. A graph
/// builds one from its own tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetachedNode {
    pub(super) node_id: NodeId,
    pub(super) node: Node,
    pub(super) wiring: Wiring,
    pub(super) ghost_wiring: GhostWiring,
}

impl DetachedNode {
    pub const fn node_id(&self) -> NodeId {
        self.node_id
    }

    pub const fn node(&self) -> &Node {
        &self.node
    }

    pub const fn wiring(&self) -> &Wiring {
        &self.wiring
    }

    pub const fn ghost_wiring(&self) -> &GhostWiring {
        &self.ghost_wiring
    }
}

/// A ghost node taken out of a graph, with each ghost that touched it. A graph builds one from its
/// own tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DetachedGhost {
    pub(super) node_id: NodeId,
    pub(super) ghost: GhostNode,
    pub(super) wiring: GhostWiring,
}
