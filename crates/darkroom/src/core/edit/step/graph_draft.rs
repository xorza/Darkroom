//! [`GraphDraft`]: an edit of one graph and its view, as it is made up.

use std::collections::BTreeSet;

use glam::Vec2;
use scenarium::{
    DetachedNode, Graph as CoreGraph, GraphId, InputPort, InputState, Node, NodeId, NodeState,
    Subscription, SubscriptionState,
};

use crate::core::document::Document;
use crate::core::document::graph_view::{GraphView, NodePlacement};
use crate::core::document::item_id::ItemId;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::step::graph_patch::GraphPatch;

/// The [`GraphPatch`] of one edit, over the graph and view it reads each old value from. Two rules
/// hold in one place here: a wire that ends takes its route along, and [`Self::finish`] removes
/// each tie left with no wire.
#[derive(Debug)]
pub(crate) struct GraphDraft<'a> {
    graph: &'a CoreGraph,
    view: &'a GraphView,
    patch: GraphPatch,
}

impl<'a> GraphDraft<'a> {
    pub(crate) fn new(document: &'a Document, graph: GraphId) -> Self {
        Self {
            graph: document.graphs.graph(graph),
            view: document.view(graph),
            patch: GraphPatch::default(),
        }
    }

    /// Add `node` with no wiring, under an id the graph does not hold.
    pub(crate) fn add_node(&mut self, node_id: NodeId, node: Node, placement: NodePlacement) {
        *self.node(node_id) = NodeState::Live(node);
        *self.placement(node_id) = Some(placement);
    }

    /// The node `node_id` as the edit leaves it, to be changed; `None` for none or a ghost node.
    pub(crate) fn node_mut(&mut self, node_id: NodeId) -> Option<&mut Node> {
        match self.node(node_id) {
            NodeState::Live(node) => Some(node),
            NodeState::Ghost(_) | NodeState::Absent => None,
        }
    }

    /// Take out the node or ghost node `node_id` with its wiring. Each input it fed, by a wire or a
    /// ghost of one, which is left unbound.
    pub(crate) fn remove_node(&mut self, node_id: NodeId) -> Vec<InputPort> {
        let fed = self
            .unwire(node_id)
            .into_iter()
            .filter_map(|wire| match wire {
                WireKey::Data(DataWire { output, input }) if output.node_id == node_id => {
                    Some(input)
                }
                WireKey::Data(_) | WireKey::Event(_) => None,
            })
            .collect();
        *self.node(node_id) = NodeState::Absent;
        *self.placement(node_id) = None;
        *self.selected(ItemId::Node(node_id)) = false;
        fed
    }

    /// Put `record` in place of the node or ghost node of its id, where that stands. Each wire that
    /// `moved` takes to one the record holds, live or a ghost, takes its route along.
    pub(crate) fn replace_node(
        &mut self,
        record: &DetachedNode,
        moved: impl Fn(WireKey) -> Option<WireKey>,
    ) {
        let ended = self.unwire(record.node_id());
        *self.node(record.node_id()) = NodeState::Live(record.node().clone());
        let (live, ghosts) = (record.wiring(), record.ghost_wiring());
        for (port, binding) in live.bindings() {
            self.set_input(port, InputState::Live(binding.clone()));
        }
        for (port, ghost) in ghosts.bindings() {
            self.set_input(port, InputState::Ghost(ghost.clone()));
        }
        for subscription in live.subscriptions() {
            self.set_subscription(subscription, SubscriptionState::Live);
        }
        for (subscription, ghost) in ghosts.subscriptions() {
            self.set_subscription(subscription, SubscriptionState::Ghost(ghost.clone()));
        }
        let held: BTreeSet<WireKey> = WireKey::of_wiring(live)
            .chain(WireKey::of_ghosts(ghosts))
            .collect();
        for wire in ended {
            if let Some(route) = self.view.routes.get(&wire)
                && let Some(wire) = moved(wire)
                && held.contains(&wire)
            {
                *self.route(wire) = Some(route.clone());
            }
        }
    }

    /// Unbind each input of `node_id`, and end each wire that touches it, live or a ghost, which
    /// it returns.
    fn unwire(&mut self, node_id: NodeId) -> Vec<WireKey> {
        let (live, ghosts) = (self.graph.wiring(), self.graph.ghost_wiring());
        let wires: Vec<WireKey> = WireKey::touching(self.graph, node_id).collect();
        for (port, _) in live.bindings_on(node_id) {
            self.set_input(port, InputState::Unbound);
        }
        for (port, _) in ghosts.bindings_on(node_id) {
            self.set_input(port, InputState::Unbound);
        }
        for &wire in &wires {
            match wire {
                WireKey::Data(wire) => self.set_input(wire.input, InputState::Unbound),
                WireKey::Event(subscription) => {
                    self.set_subscription(subscription, SubscriptionState::Absent);
                }
            }
        }
        wires
    }

    /// Make `input` hold `to`. A wire that leaves its output ends, a ghost wire as a live one; one
    /// to the same output keeps its route, as a restored ghost is the wire it was.
    pub(crate) fn set_input(&mut self, input: InputPort, to: InputState) {
        let graph = self.graph;
        let held = self.patch.inputs.entry(input, || graph.input_state(input));
        let ended = held.output().filter(|&output| to.output() != Some(output));
        *held = to;
        if let Some(output) = ended {
            self.end_route(WireKey::Data(DataWire { output, input }));
        }
    }

    /// [`Self::set_input`] for a subscription.
    pub(crate) fn set_subscription(&mut self, subscription: Subscription, to: SubscriptionState) {
        let graph = self.graph;
        let ends = to == SubscriptionState::Absent;
        *self
            .patch
            .subscriptions
            .entry(subscription, || graph.subscription_state(subscription)) = to;
        if ends {
            self.end_route(WireKey::Event(subscription));
        }
    }

    /// Make room for the places of `count` nodes, which a drag moves each frame.
    pub(crate) fn reserve_places(&mut self, count: usize) {
        self.patch.placements.reserve(count);
    }

    /// Move `item` to `pos`; one the view does not hold stays away.
    pub(crate) fn set_pos(&mut self, item: ItemId, pos: Vec2) {
        match item {
            ItemId::Node(node_id) => {
                if let Some(placement) = self.placement_mut(node_id) {
                    placement.pos = pos;
                }
            }
            ItemId::Tie(tie) => {
                if let Some(tie) = self.tie_mut(tie) {
                    tie.pos = pos;
                }
            }
        }
    }

    /// The place the edit leaves the node or ghost node `node_id`, to be changed.
    pub(crate) fn placement_mut(&mut self, node_id: NodeId) -> Option<&mut NodePlacement> {
        self.placement(node_id).as_mut()
    }

    /// Add `tie`, which a route is then to name.
    pub(crate) fn add_tie(&mut self, id: TieId, tie: Tie) {
        *self.tie(id) = Some(tie);
    }

    /// What the edit leaves of `tie`, to be changed.
    pub(crate) fn tie_mut(&mut self, tie: TieId) -> Option<&mut Tie> {
        self.tie(tie).as_mut()
    }

    pub(crate) fn select_only(&mut self, items: &BTreeSet<ItemId>) {
        for &item in self.view.selected.symmetric_difference(items) {
            *self.selected(item) = items.contains(&item);
        }
    }

    /// The route the edit leaves `wire`.
    pub(crate) fn held_route(&self, wire: WireKey) -> Option<&Route> {
        match self.patch.routes.get(wire) {
            Some(route) => route.as_ref(),
            None => self.view.routes.get(&wire),
        }
    }

    pub(crate) fn set_route(&mut self, wire: WireKey, route: Route) {
        *self.route(wire) = Some(route);
    }

    /// End the route of `wire`, which ends.
    pub(crate) fn end_route(&mut self, wire: WireKey) {
        *self.route(wire) = None;
    }

    /// Take `wire` out of `tie`: its route goes on without it, or goes when it held only `tie`.
    pub(crate) fn leave(&mut self, wire: WireKey, tie: TieId) {
        let route = self.route(wire);
        *route = route
            .as_ref()
            .expect("a wire leaves a tie it runs through")
            .without(tie);
    }

    /// Remove `tie`, and take every wire through it out of it.
    pub(crate) fn remove_tie(&mut self, tie: TieId) {
        let through: BTreeSet<WireKey> = self
            .view
            .routes
            .keys()
            .copied()
            .chain(self.patch.routes.iter().map(|swap| swap.key))
            .filter(|&wire| {
                self.held_route(wire)
                    .is_some_and(|route| route.contains(tie))
            })
            .collect();
        for wire in through {
            self.leave(wire, tie);
        }
        self.drop_tie(tie);
    }

    /// The patch that makes the document what this draft leaves: nothing where it leaves it as it
    /// is. Each tie that a changed route named before and no route names after goes too, as a tie
    /// holds at least one wire.
    pub(crate) fn finish(mut self) -> GraphPatch {
        let named_before: BTreeSet<TieId> = self
            .patch
            .routes
            .iter()
            .filter_map(|swap| swap.value.from.as_ref())
            .flatten()
            .copied()
            .collect();
        for tie in named_before {
            if !self.routed(tie) {
                self.drop_tie(tie);
            }
        }
        self.patch.drop_unchanged();
        self.patch
    }

    fn drop_tie(&mut self, tie: TieId) {
        *self.tie(tie) = None;
        *self.selected(ItemId::Tie(tie)) = false;
    }

    fn routed(&self, tie: TieId) -> bool {
        let kept = self
            .view
            .routes
            .iter()
            .filter(|(wire, _)| self.patch.routes.get(**wire).is_none())
            .map(|(_, route)| route);
        let written = self.patch.routes.iter();
        kept.chain(written.filter_map(|swap| swap.value.to.as_ref()))
            .any(|route| route.contains(tie))
    }

    fn node(&mut self, node_id: NodeId) -> &mut NodeState {
        let graph = self.graph;
        self.patch
            .nodes
            .entry(node_id, || graph.node_state(node_id))
    }

    fn placement(&mut self, node_id: NodeId) -> &mut Option<NodePlacement> {
        let view = self.view;
        self.patch
            .placements
            .entry(node_id, || view.node_placements.get(&node_id).copied())
    }

    fn tie(&mut self, tie: TieId) -> &mut Option<Tie> {
        let view = self.view;
        self.patch.ties.entry(tie, || view.ties.get(&tie).copied())
    }

    fn route(&mut self, wire: WireKey) -> &mut Option<Route> {
        let view = self.view;
        self.patch
            .routes
            .entry(wire, || view.routes.get(&wire).cloned())
    }

    fn selected(&mut self, item: ItemId) -> &mut bool {
        let view = self.view;
        self.patch
            .selected
            .entry(item, || view.selected.contains(&item))
    }
}
