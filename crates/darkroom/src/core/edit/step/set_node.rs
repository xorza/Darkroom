//! [`SetNode`]: a node added to the document, removed from it or replaced in it.

use scenarium::{DetachedGhost, DetachedNode, GraphId, InputPort, NodeId};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::item_id::ItemId;
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::edit_facts::EditFacts;
use crate::core::edit::step::change::{Change, Direction};
use crate::core::edit::step::reversible::Reversible;
use crate::core::edit::step::set_ties::SetTies;

/// What the document holds of one node, as the record its detach leaves: a graph node with its
/// wiring, or a ghost node with the ghosts that touch it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Held {
    Node(DetachedNode),
    Ghost(DetachedGhost),
}

impl Held {
    const fn node_id(&self) -> NodeId {
        match self {
            Self::Node(record) => record.node_id(),
            Self::Ghost(record) => record.node_id(),
        }
    }
}

/// Everything the document holds about one node: the node or ghost node with every edge that
/// touched it, its placement, and whether it was selected.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct NodeEntry {
    held: Held,
    /// Restored verbatim, so an undone delete comes back at its depth, not frontmost.
    placement: NodePlacement,
    /// Removal prunes it, a restore re-adds it.
    selected: bool,
}

impl NodeEntry {
    /// Read `node_id`'s whole entry out of `graph` of `document`, a node or a ghost node, or `None`
    /// when the graph no longer holds it, the ordinary outcome of an intent spanning frames.
    pub(crate) fn capture(document: &Document, graph: GraphId, node_id: NodeId) -> Option<Self> {
        let held = document.graphs.graph(graph);
        let held = match held.snapshot_node(node_id) {
            Some(record) => Held::Node(record),
            None => Held::Ghost(held.snapshot_ghost_node(node_id)?),
        };
        let view = document.view(graph);
        Some(Self {
            placement: *view
                .node_placements
                .get(&node_id)
                .expect("the view places every node and ghost node"),
            selected: view.selected.contains(&ItemId::Node(node_id)),
            held,
        })
    }

    /// Each wire that touches this node, live or a ghost: all of a ghost node's are ghosts.
    pub(crate) fn wires(&self) -> impl Iterator<Item = WireKey> + '_ {
        let (live, ghosts) = match &self.held {
            Held::Node(record) => (Some(record.wiring()), record.ghost_wiring()),
            Held::Ghost(record) => (None, record.wiring()),
        };
        live.into_iter()
            .flat_map(WireKey::of_wiring)
            .chain(WireKey::of_ghosts(ghosts))
    }

    /// `record` where this node is: at its place and depth, selected as it is.
    pub(crate) const fn replaced_by(&self, record: DetachedNode) -> Self {
        Self {
            held: Held::Node(record),
            placement: self.placement,
            selected: self.selected,
        }
    }

    const fn node_id(&self) -> NodeId {
        self.held.node_id()
    }

    fn restore(&self, document: &mut Document, graph: GraphId) {
        let slot = document.slot_mut(graph);
        match &self.held {
            Held::Node(record) => slot.graph.attach_node(record.clone()),
            Held::Ghost(record) => slot.graph.attach_ghost_node(record.clone()),
        }
        let node_id = self.node_id();
        slot.view.node_placements.insert(node_id, self.placement);
        if self.selected {
            slot.view.selected.insert(ItemId::Node(node_id));
        }
    }

    /// Drop the node, leaving the views that show it, and check that what came out is what the step
    /// will put back: a divergence means the document held wiring the history never captured, which
    /// an undo would silently discard.
    fn take_out(&self, document: &mut Document, graph: GraphId) {
        let node_id = self.node_id();
        let removed = match self.held {
            Held::Node(_) => Held::Node(document.detach_node(graph, node_id)),
            Held::Ghost(_) => Held::Ghost(document.detach_ghost_node(graph, node_id)),
        };
        debug_assert_eq!(
            removed, self.held,
            "removal diverged from the step that recorded it"
        );
    }
}

/// A node's whole entry coming into the document, leaving it, or giving its place to another, so
/// each intent that does one of them lowers to this one step.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SetNode {
    edit: NodeEdit,
    /// The routes of the wires a removal ends or a replacement moves, and each tie that only they
    /// held. Empty for an insertion.
    ties: SetTies,
}

#[derive(Debug, Serialize, Deserialize)]
enum NodeEdit {
    Insertion(NodeEntry),
    Removal(NodeEntry),
    /// Both under one id. Boxed: two entries.
    Replacement(Box<Change<NodeEntry>>),
}

impl SetNode {
    /// Put a freshly authored node into the document, unselected.
    pub(crate) fn insertion(detached: DetachedNode, placement: NodePlacement) -> Self {
        Self {
            edit: NodeEdit::Insertion(NodeEntry {
                held: Held::Node(detached),
                placement,
                selected: false,
            }),
            ties: SetTies::default(),
        }
    }

    /// Take `entry`'s node out of the document, with `ties`, the routes of its wires.
    pub(crate) const fn removal(entry: NodeEntry, ties: SetTies) -> Self {
        Self {
            edit: NodeEdit::Removal(entry),
            ties,
        }
    }

    /// Put one node in place of another of the same id, with `ties`, the routes of their wires.
    pub(crate) fn replacement(entry: Change<NodeEntry>, ties: SetTies) -> Self {
        debug_assert_eq!(entry.from.node_id(), entry.to.node_id());
        Self {
            edit: NodeEdit::Replacement(Box::new(entry)),
            ties,
        }
    }

    /// The inputs a removal's node fed, by a wire or a ghost of one, which its removal leaves
    /// unbound; none for another edit.
    pub(crate) fn fed_inputs(&self) -> impl Iterator<Item = InputPort> + '_ {
        let removed = match &self.edit {
            NodeEdit::Removal(entry) => Some(entry),
            NodeEdit::Insertion(_) | NodeEdit::Replacement(_) => None,
        };
        removed.into_iter().flat_map(|entry| {
            let node_id = entry.node_id();
            entry.wires().filter_map(move |wire| match wire {
                WireKey::Data(DataWire { output, input }) if output.node_id == node_id => {
                    Some(input)
                }
                WireKey::Data(_) | WireKey::Event(_) => None,
            })
        })
    }

    /// The entry the document holds once this is written `dir`, if any.
    fn entry_after(&self, dir: Direction) -> Option<&NodeEntry> {
        match (&self.edit, dir) {
            (NodeEdit::Insertion(entry), Direction::Forward)
            | (NodeEdit::Removal(entry), Direction::Backward) => Some(entry),
            (NodeEdit::Insertion(_), Direction::Backward)
            | (NodeEdit::Removal(_), Direction::Forward) => None,
            (NodeEdit::Replacement(entry), dir) => Some(entry.half(dir)),
        }
    }
}

impl Reversible for SetNode {
    fn write(&self, document: &mut Document, graph: GraphId, dir: Direction) {
        let leaving = self.entry_after(dir.reversed());
        if let Some(entry) = leaving {
            entry.take_out(document, graph);
        }
        if let Some(entry) = self.entry_after(dir) {
            entry.restore(document, graph);
        }
        // After both, so what shows a node replaced stays open on the one in its place.
        if leaving.is_some() {
            document.prune_views(&mut |_| {});
        }
        self.ties.write(document, graph, dir);
    }

    fn is_noop(&self) -> bool {
        match &self.edit {
            NodeEdit::Insertion(_) | NodeEdit::Removal(_) => false,
            NodeEdit::Replacement(entry) => entry.unchanged() && self.ties.is_noop(),
        }
    }

    fn dirties_document(&self) -> bool {
        true
    }

    fn facts(&self) -> EditFacts {
        EditFacts {
            node_set: true,
            program: true,
            definition: true,
            ..EditFacts::NONE
        }
    }
}
