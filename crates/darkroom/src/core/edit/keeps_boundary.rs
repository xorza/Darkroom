//! Which boundary nodes a compound never goes without.

use scenarium::{Boundary, Graph, Node, NodeId};

/// Whether `node_id` is a boundary node `graph` keeps: its `Outputs` node, or its last `Inputs`
/// node. A selection that holds one deletes the rest.
pub(crate) fn keeps_boundary(graph: &Graph, node_id: NodeId) -> bool {
    match graph.find(node_id).and_then(Node::boundary) {
        Some(Boundary::Outputs) => true,
        Some(Boundary::Inputs) => {
            graph
                .iter()
                .filter(|node| node.boundary() == Some(Boundary::Inputs))
                .count()
                == 1
        }
        None => false,
    }
}
