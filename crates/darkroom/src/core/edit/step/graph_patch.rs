//! [`GraphPatch`]: an edit of one graph and its view.

use scenarium::{
    GraphId, InputPort, InputState, NodeId, NodeState, Subscription, SubscriptionState,
};
use serde::{Deserialize, Serialize};

use crate::core::document::graph_view::NodePlacement;
use crate::core::document::item_id::ItemId;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieId};
use crate::core::document::wire_key::WireKey;
use crate::core::document::{Document, GraphSlot};
use crate::core::edit::step::change::{Change, Direction};
use crate::core::edit::step::swaps::Swaps;
use crate::core::edit::step_facts::Reach;

/// Each thing one edit changes of a graph and its view, before and after, by what names it; `None`
/// is what the document does not hold. Made by a
/// [`GraphDraft`](crate::core::edit::step::graph_draft::GraphDraft) alone, which reads each
/// `from` out of the document and ends a wire's route with the wire.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct GraphPatch {
    /// Each node and ghost node without its wiring, which the two tables after it hold.
    pub(super) nodes: Swaps<NodeId, NodeState>,
    pub(super) inputs: Swaps<InputPort, InputState>,
    pub(super) subscriptions: Swaps<Subscription, SubscriptionState>,
    pub(super) placements: Swaps<NodeId, Option<NodePlacement>>,
    pub(super) ties: Swaps<TieId, Option<Tie>>,
    pub(super) routes: Swaps<WireKey, Option<Route>>,
    pub(super) selected: Swaps<ItemId, bool>,
}

impl GraphPatch {
    /// Write one half of each change into `graph` of `document`: the "to" half going forward, the
    /// "from" half going back. Applying then reverting leaves `document` exactly as found.
    pub(super) fn write(&self, document: &mut Document, graph: GraphId, dir: Direction) {
        if cfg!(debug_assertions) {
            self.assert_left(document, graph, dir);
        }
        let GraphSlot { graph: held, view } = document.slot_mut(graph);
        for swap in &self.nodes {
            held.set_node_state(swap.key, swap.value.half(dir).clone());
        }
        for swap in &self.inputs {
            held.set_input_state(swap.key, swap.value.half(dir).clone());
        }
        for swap in &self.subscriptions {
            held.set_subscription_state(swap.key, swap.value.half(dir).clone());
        }
        self.placements.write_into(&mut view.node_placements, dir);
        self.ties.write_into(&mut view.ties, dir);
        self.routes.write_into(&mut view.routes, dir);
        for swap in &self.selected {
            if *swap.value.half(dir) {
                view.selected.insert(swap.key);
            } else {
                view.selected.remove(&swap.key);
            }
        }
        let mut nodes = self.nodes.iter();
        if nodes.any(|swap| *swap.value.half(dir.reversed()) != NodeState::Absent) {
            document.prune_views();
        }
    }

    /// Assert that the document holds the half this goes over: a slot that differs was written past
    /// the history, and what it holds would be lost.
    fn assert_left(&self, document: &Document, graph: GraphId, dir: Direction) {
        let (held, view) = (document.graphs.graph(graph), document.view(graph));
        self.nodes.assert_left(dir, |id| held.node_state(id));
        self.inputs.assert_left(dir, |port| held.input_state(port));
        self.subscriptions
            .assert_left(dir, |key| held.subscription_state(key));
        self.placements
            .assert_left(dir, |id| view.node_placements.get(&id).copied());
        self.ties
            .assert_left(dir, |tie| view.ties.get(&tie).copied());
        self.routes
            .assert_left(dir, |wire| view.routes.get(&wire).cloned());
        self.selected
            .assert_left(dir, |item| view.selected.contains(&item));
    }

    /// Fold in `next`, a later edit of the same graph.
    pub(super) fn absorb(&mut self, next: Self) {
        let Self {
            nodes,
            inputs,
            subscriptions,
            placements,
            ties,
            routes,
            selected,
        } = next;
        self.nodes.absorb(nodes);
        self.inputs.absorb(inputs);
        self.subscriptions.absorb(subscriptions);
        self.placements.absorb(placements);
        self.ties.absorb(ties);
        self.routes.absorb(routes);
        self.selected.absorb(selected);
    }

    pub(super) fn drop_unchanged(&mut self) {
        let Self {
            nodes,
            inputs,
            subscriptions,
            placements,
            ties,
            routes,
            selected,
        } = self;
        nodes.drop_unchanged();
        inputs.drop_unchanged();
        subscriptions.drop_unchanged();
        placements.drop_unchanged();
        ties.drop_unchanged();
        routes.drop_unchanged();
        selected.drop_unchanged();
    }

    /// Whether either half leaves the document as it is: a stale intent, a click on what is
    /// already in front, or a gesture that ended where it started.
    pub(super) fn is_noop(&self) -> bool {
        let Self {
            nodes,
            inputs,
            subscriptions,
            placements,
            ties,
            routes,
            selected,
        } = self;
        nodes.changes_nothing()
            && inputs.changes_nothing()
            && subscriptions.changes_nothing()
            && placements.changes_nothing()
            && ties.changes_nothing()
            && routes.changes_nothing()
            && selected.changes_nothing()
    }

    /// A node's depth is saved with its place, but a bare restack or a selection is not worth a
    /// save prompt.
    pub(super) fn reach(&self) -> Reach {
        let mut nodes = self.nodes.iter();
        let mut placements = self.placements.iter();
        if !self.inputs.changes_nothing()
            || !self.subscriptions.changes_nothing()
            || nodes.any(|swap| !swap.value.unchanged() && !renames(&swap.value))
        {
            Reach::Program
        } else if !self.nodes.changes_nothing() {
            Reach::Definition
        } else if placements.any(|swap| moves(&swap.value))
            || !self.ties.changes_nothing()
            || !self.routes.changes_nothing()
        {
            Reach::Layout
        } else {
            Reach::Navigation
        }
    }
}

/// Whether a node keeps all but its name.
fn renames(change: &Change<NodeState>) -> bool {
    let (NodeState::Live(from), NodeState::Live(to)) = (&change.from, &change.to) else {
        return false;
    };
    let mut renamed = from.clone();
    renamed.name.clone_from(&to.name);
    renamed == *to
}

fn moves(change: &Change<Option<NodePlacement>>) -> bool {
    let pos = |placement: &Option<NodePlacement>| placement.map(|placement| placement.pos);
    pos(&change.from) != pos(&change.to)
}
