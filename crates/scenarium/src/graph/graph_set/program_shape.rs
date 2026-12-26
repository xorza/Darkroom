//! [`ProgramShape`]: what a graph expands into, held to the bounds every graph keeps.

use hashbrown::HashMap;

use crate::graph::Graph;
use crate::graph::node::{Node, NodeKind};
use crate::identity::CompoundId;
use crate::identity::program_id::ProgramId;

/// What a graph expands into: how deep its program paths run and how much a compile visits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProgramShape {
    /// How many graphs deep it runs, itself included: 1 with a func, one more per enclosing
    /// instance, whatever the innermost graph holds.
    pub levels: usize,
    /// The program nodes and the instances it expands into, all a compile visits: an instance
    /// counts itself, or a compound that holds no func could be placed without end.
    pub node_count: usize,
}

impl ProgramShape {
    /// The deepest a graph nests, as a [`ProgramId`] holds this many ids.
    pub const MAX_LEVELS: usize = ProgramId::MAX_LEN;
    /// The most program nodes and instances a graph expands into: 2¹⁶, past any graph wired by hand yet small
    /// enough that a blowup is a refused edit, not a compile that runs out of memory.
    pub const MAX_NODES: usize = 1 << 16;

    pub(super) fn of_node(kind: &NodeKind, shapes: &HashMap<CompoundId, Self>) -> Self {
        match kind {
            NodeKind::Body { .. } => Self {
                levels: 1,
                node_count: 1,
            },
            NodeKind::Instance { compound, .. } => {
                let inner = shapes
                    .get(compound)
                    .expect("a placed compound's shape is known before its instance's");
                Self {
                    levels: inner.levels.max(1) + 1,
                    node_count: inner.node_count.saturating_add(1),
                }
            }
            NodeKind::Boundary(_) => Self::default(),
        }
    }

    pub(super) fn beside(self, other: Self) -> Self {
        Self {
            levels: self.levels.max(other.levels),
            node_count: self.node_count.saturating_add(other.node_count),
        }
    }

    pub(super) fn of_nodes<'a>(
        nodes: impl IntoIterator<Item = &'a Node>,
        shapes: &HashMap<CompoundId, Self>,
    ) -> Self {
        nodes.into_iter().fold(Self::default(), |shape, node| {
            shape.beside(Self::of_node(&node.kind, shapes))
        })
    }

    pub(super) fn of_graph(graph: &Graph, shapes: &HashMap<CompoundId, Self>) -> Self {
        Self::of_nodes(graph.nodes.values(), shapes)
    }
}
