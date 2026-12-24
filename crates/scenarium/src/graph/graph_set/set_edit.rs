//! [`SetEdit`]: a set as an edit would leave it, which its bounds are asked of before a step runs.

use std::collections::BTreeMap;

use crate::graph::Graph;
use crate::graph::graph_set::GraphSet;
use crate::graph::node::Node;
use crate::identity::{CompoundId, GraphId, NodeId};

/// What an edit would put into a set and take out of it.
#[derive(Debug, Default)]
pub(super) struct SetEdit<'a> {
    /// Whole graphs put in, each under its compound's id, held or not.
    pub(super) definitions: BTreeMap<CompoundId, &'a Graph>,
    pub(super) nodes: Option<NodeEdit<'a>>,
}

/// Nodes put into one graph, and the one they take the place of.
#[derive(Debug)]
pub(super) struct NodeEdit<'a> {
    pub(super) graph: GraphId,
    pub(super) removed: Option<NodeId>,
    pub(super) added: Vec<&'a Node>,
}

impl SetEdit<'_> {
    /// Each compound `set` would hold, in id order.
    pub(super) fn compounds(&self, set: &GraphSet) -> Vec<CompoundId> {
        let mut ids: Vec<CompoundId> = set
            .bodies
            .keys()
            .chain(self.definitions.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub(super) fn holds(&self, set: &GraphSet, id: CompoundId) -> bool {
        set.bodies.contains_key(&id) || self.definitions.contains_key(&id)
    }

    /// The nodes `graph` of `set` would hold.
    ///
    /// # Panics
    /// If neither the set nor the edit holds `graph`.
    pub(super) fn nodes<'s>(
        &'s self,
        set: &'s GraphSet,
        graph: GraphId,
    ) -> impl Iterator<Item = &'s Node> {
        let held = match graph {
            GraphId::Compound(id) if let Some(definition) = self.definitions.get(&id) => definition,
            _ => set.graph(graph),
        };
        let edit = self.nodes.as_ref().filter(|edit| edit.graph == graph);
        let removed = edit.and_then(|edit| edit.removed);
        held.nodes
            .iter()
            .filter(move |(id, _)| Some(**id) != removed)
            .map(|(_, node)| node)
            .chain(edit.into_iter().flat_map(|edit| edit.added.iter().copied()))
    }
}
