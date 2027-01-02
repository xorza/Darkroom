//! [`Fragment`]: a set of nodes of one graph, with what joins them, as it moves.
//!
//! # Decisions
//!
//! - **One fragment is what Duplicate, Copy, Paste, Collapse and Expand move.** Duplicate is a
//!   capture and a paste into the same graph, as Unreal's graph editors duplicate by copying and
//!   pasting the selection. Refused: the copy written out once per command, five times.
//! - **A copy keeps the ghosts of its nodes as ghosts.** What a person made is not dropped in
//!   silence, as at a load, and a tie on a ghost wire has its wire. Refused: leaving them out, or
//!   only their ties, which hides the loss.
//! - **A fragment binds a node before the nodes that feed it.** Each bind asks whether it closes a
//!   loop, by a walk over all that feeds the producer
//!   ([`Graph::admit_bind`](scenarium::Graph::admit_bind)), and in this order nothing of the
//!   fragment feeds it yet. Bound in any other order, 1,000 nodes in a grid walked their ancestors
//!   once a wire. Refused: one intent and one step for all the nodes, a second form of each to add
//!   and remove them by.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::mem;

use glam::Vec2;
use scenarium::{
    Binding, CompoundId, ConstValue, EventPort, FuncId, GhostSource, GhostWiring,
    Graph as CoreGraph, GraphId, InputPort, InputState, Library, Node, NodeId, OutputPort,
    Subscription, SubscriptionState, TriggerPort, Wiring,
};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::item_id::ItemId;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::core::edit::unwired;

/// A set of nodes of one graph with the wiring and ties among them: [`Self::capture`] reads them
/// out of the document, [`Self::remap`] gives them fresh ids, and [`Self::into_intents`] lands them
/// as the edits that add them.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fragment {
    /// Back to front, as each lands in front of those before it.
    nodes: Vec<FragmentNode>,
    /// What its nodes' inputs hold, and each subscription of its nodes: among its nodes, or from a
    /// node outside them that [`IncomingWires::Keep`] keeps.
    wiring: Wiring,
    /// Its nodes' ghosts, likewise.
    ghost_wiring: GhostWiring,
    /// Each tie only wires among its nodes run through.
    ties: BTreeMap<TieId, Tie>,
    /// The route of each wire through its ties.
    routes: BTreeMap<WireKey, Route>,
}

/// A node of a [`Fragment`] with its place.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FragmentNode {
    node_id: NodeId,
    node: Node,
    pos: Vec2,
}

/// The nodes of `items` a copy or a collapse takes: `graph`'s nodes, but for a ghost node, as a copy
/// of a node that cannot run has little use, and a boundary node, as it shows the interface of the
/// compound it stands in.
pub(crate) fn movable<'a>(
    graph: &'a CoreGraph,
    items: &'a BTreeSet<ItemId>,
) -> impl Iterator<Item = NodeId> + 'a {
    let nodes = items.iter().filter_map(|item| item.node());
    nodes.filter(|&node_id| {
        graph
            .find(node_id)
            .is_some_and(|node| node.boundary().is_none())
    })
}

/// What [`Fragment::remap`] makes of a fragment.
#[derive(Debug)]
pub(crate) struct Remapped {
    pub(crate) fragment: Fragment,
    /// The fresh id of each node, by the one it had.
    pub(crate) nodes: HashMap<NodeId, NodeId>,
}

impl Fragment {
    /// The nodes of `items` in `graph` of `document`, back to front, with what joins them. A
    /// wire or a subscription that reaches a node from outside goes as `incoming` says: dropped,
    /// leaving a data input's declared default, or kept on the outside producer or emitter. It
    /// takes the [`movable`] ones alone.
    pub(crate) fn capture(
        document: &Document,
        graph: GraphId,
        library: &Library,
        items: &BTreeSet<ItemId>,
        incoming: IncomingWires,
    ) -> Self {
        let (held, view) = (document.graphs.graph(graph), document.view(graph));
        let scope = document.graphs.scope(library, graph);
        let inside: BTreeSet<NodeId> = movable(held, items).collect();
        let placement = |node_id: NodeId| {
            view.node_placements
                .get(&node_id)
                .expect("the view places every node the graph holds")
        };
        let keeps = |node_id: NodeId| incoming == IncomingWires::Keep || inside.contains(&node_id);
        let mut stacked: Vec<NodeId> = inside.iter().copied().collect();
        stacked.sort_unstable_by_key(|&node_id| (placement(node_id).z, node_id));
        let mut nodes = Vec::with_capacity(inside.len());
        let mut wiring = Wiring::default();
        let mut ghost_wiring = GhostWiring::default();
        for node_id in stacked {
            for (port, binding) in held.wiring().bindings_on(node_id) {
                let binding = match binding {
                    Binding::Wire(source) if !keeps(source.node_id) => {
                        unwired::binding(held, scope, port)
                    }
                    Binding::Wire(_) | Binding::Const(_) => Some(binding.clone()),
                };
                if let Some(binding) = binding {
                    wiring.bind(port, binding);
                }
            }
            for (port, ghost) in held.ghost_wiring().bindings_on(node_id) {
                if ghost.output().is_none_or(|source| keeps(source.node_id)) {
                    ghost_wiring.bind(port, ghost.clone());
                } else if let Some(default) = unwired::binding(held, scope, port) {
                    wiring.bind(port, default);
                }
            }
            nodes.push(FragmentNode {
                node_id,
                node: held
                    .find(node_id)
                    .expect("`inside` holds graph nodes")
                    .clone(),
                pos: placement(node_id).pos,
            });
        }
        let copied = |subscription: Subscription| {
            inside.contains(&subscription.trigger.node_id) && keeps(subscription.event.node_id)
        };
        for subscription in held.wiring().subscriptions() {
            if copied(subscription) {
                wiring.subscribe(subscription);
            }
        }
        for (subscription, ghost) in held.ghost_wiring().subscriptions() {
            if copied(subscription) {
                ghost_wiring.subscribe(subscription, ghost.clone());
            }
        }
        let ties: BTreeMap<TieId, Tie> = view
            .ties_within(|node_id| inside.contains(&node_id))
            .into_iter()
            .map(|tie| (tie, view.ties[&tie]))
            .collect();
        // A tie that also holds a wire leaving the set is not captured, so its step drops out.
        let routes = view
            .routes
            .iter()
            .filter_map(|(&wire, route)| {
                let held = route.iter().copied().filter(|tie| ties.contains_key(tie));
                Some((wire, Route::checked(held).ok()?))
            })
            .collect();
        Self {
            nodes,
            wiring,
            ghost_wiring,
            ties,
            routes,
        }
    }

    pub(crate) fn placed(&self) -> impl Iterator<Item = CompoundId> + '_ {
        let mut seen = BTreeSet::new();
        self.nodes
            .iter()
            .filter_map(|node| node.node.compound())
            .filter(move |&id| seen.insert(id))
    }

    /// The func each of its nodes is declared by, a built-in's included.
    pub(crate) fn funcs(&self) -> impl Iterator<Item = FuncId> + '_ {
        self.nodes
            .iter()
            .filter_map(|held| held.node.declared_func())
    }

    /// Point each instance at `to`'s answer for the compound it places, as a paste does with a
    /// compound that comes in under a fresh id.
    pub(crate) fn repoint(&mut self, to: impl Fn(CompoundId) -> CompoundId) {
        for fragment_node in &mut self.nodes {
            if let Some(placed) = fragment_node.node.compound() {
                fragment_node.node.set_compound(to(placed));
            }
        }
    }

    /// Its nodes and their wiring as a graph, for a library to read them against.
    ///
    /// # Panics
    /// If it is not whole ([`Self::is_whole`]).
    pub(crate) fn graph(&self) -> CoreGraph {
        let mut graph = CoreGraph::default();
        for held in &self.nodes {
            graph.insert(held.node_id, held.node.clone());
        }
        for (port, binding) in self.wiring.bindings() {
            graph.set_input_state(port, InputState::Live(binding.clone()));
        }
        for (port, ghost) in self.ghost_wiring.bindings() {
            graph.set_input_state(port, InputState::Ghost(ghost.clone()));
        }
        for subscription in self.wiring.subscriptions() {
            graph.set_subscription_state(subscription, SubscriptionState::Live);
        }
        for (subscription, ghost) in self.ghost_wiring.subscriptions() {
            graph.set_subscription_state(subscription, SubscriptionState::Ghost(ghost.clone()));
        }
        graph
    }

    /// Take what a library made of [`Self::graph`]: each node as it reads it, and the wiring. A
    /// ghost stays one where the library would hold it live, as in every copy, and a node it does
    /// not resolve stays as it is, for the edit gate to refuse. A route goes with its wire, and a
    /// tie with its last route.
    pub(crate) fn enter(&mut self, mut read: CoreGraph) {
        for held in &mut self.nodes {
            if let Some(node) = read.find(held.node_id) {
                held.node = node.clone();
            }
        }
        for (port, ghost) in self.ghost_wiring.bindings() {
            if read.input_state(port) == InputState::Live(ghost.binding()) {
                read.set_input_state(port, InputState::Ghost(ghost.clone()));
            }
        }
        for (subscription, ghost) in self.ghost_wiring.subscriptions() {
            if read.subscription_state(subscription) == SubscriptionState::Live {
                read.set_subscription_state(subscription, SubscriptionState::Ghost(ghost.clone()));
            }
        }
        self.wiring = read.wiring().clone();
        self.ghost_wiring = read.ghost_wiring().clone();
        let mut routes = mem::take(&mut self.routes);
        routes.retain(|&wire, _| self.holds_wire(wire));
        let routed: HashSet<TieId> = routes.values().flat_map(Route::iter).copied().collect();
        self.ties.retain(|tie, _| routed.contains(tie));
        self.routes = routes;
    }

    /// Whether it names nothing it lacks, as a capture that drops what comes from outside does and
    /// text may not: each node under an id of its own, each end of its wiring a node of it, no
    /// input both live and a ghost, and each route one of a wire it holds, through ties it holds.
    pub(crate) fn is_whole(&self) -> bool {
        let mut nodes: HashSet<NodeId> = HashSet::new();
        let ids = self
            .node_ids()
            .all(|node_id| !node_id.is_nil() && nodes.insert(node_id));
        let holds = |node_id: NodeId| nodes.contains(&node_id);
        let bindings = self.wiring.bindings().all(|(port, binding)| match binding {
            Binding::Wire(source) => holds(port.node_id) && holds(source.node_id),
            Binding::Const(_) => holds(port.node_id),
        });
        let ghosts = self.ghost_wiring.bindings().all(|(port, ghost)| {
            holds(port.node_id)
                && self.wiring.binding(port).is_none()
                && ghost.output().is_none_or(|source| holds(source.node_id))
        });
        let ghost_subscriptions = self.ghost_wiring.subscriptions().map(|(held, _)| held);
        let subscriptions = self
            .wiring
            .subscriptions()
            .chain(ghost_subscriptions)
            .all(|held| holds(held.event.node_id) && holds(held.trigger.node_id));
        let routes = self.routes.iter().all(|(&wire, route)| {
            self.holds_wire(wire)
                && route.check().is_ok()
                && route.iter().all(|tie| self.ties.contains_key(tie))
        });
        ids && bindings && ghosts && subscriptions && routes
    }

    /// Whether `wire` is one of its wires, live or a ghost.
    fn holds_wire(&self, wire: WireKey) -> bool {
        match wire {
            WireKey::Data(DataWire { output, input }) => {
                let live = self.wiring.binding(input);
                live == Some(&Binding::Wire(output))
                    || self
                        .ghost_wiring
                        .binding(input)
                        .is_some_and(|ghost| ghost.output() == Some(output))
            }
            WireKey::Event(subscription) => {
                self.wiring.is_subscribed(subscription)
                    || self.ghost_wiring.subscription(subscription).is_some()
            }
        }
    }

    /// Each constant an input of its nodes holds, live or a ghost.
    pub(crate) fn constants(&self) -> impl Iterator<Item = &ConstValue> {
        let live = self
            .wiring
            .bindings()
            .filter_map(|(_, binding)| match binding {
                Binding::Const(value) => Some(value),
                Binding::Wire(_) => None,
            });
        let ghosts = self
            .ghost_wiring
            .bindings()
            .filter_map(|(_, ghost)| match &ghost.source {
                GhostSource::Const(value) => Some(value),
                GhostSource::Wire { .. } => None,
            });
        live.chain(ghosts)
    }

    /// The ids of its nodes, back to front.
    pub(crate) fn node_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().map(|node| node.node_id)
    }

    /// Where each of its nodes sits, back to front.
    pub(crate) fn poss(&self) -> impl Iterator<Item = Vec2> + '_ {
        self.nodes.iter().map(|node| node.pos)
    }

    /// What a paste of it selects: its nodes and its ties.
    pub(crate) fn items(&self) -> BTreeSet<ItemId> {
        let ties = self.ties.keys().copied().map(ItemId::Tie);
        self.node_ids().map(ItemId::Node).chain(ties).collect()
    }

    /// Disable each of its nodes, as a disabled instance disables what it holds.
    pub(crate) fn disable(&mut self) {
        for fragment_node in &mut self.nodes {
            fragment_node.node.disabled = true;
        }
    }

    /// This fragment under fresh ids from `fresh`, one per node in order, then one per tie.
    /// References among its nodes and ties follow; one to an outside producer or emitter stays.
    ///
    /// # Panics
    /// If it is not whole ([`Self::is_whole`]).
    pub(crate) fn remap(self, mut fresh: impl FnMut() -> u128) -> Remapped {
        let nodes: HashMap<NodeId, NodeId> = self
            .nodes
            .iter()
            .map(|node| (node.node_id, NodeId::from_u128(fresh())))
            .collect();
        let ties: HashMap<TieId, TieId> = self
            .ties
            .keys()
            .map(|&tie| (tie, TieId::from_u128(fresh())))
            .collect();
        let node = |node_id: NodeId| nodes.get(&node_id).copied().unwrap_or(node_id);
        let input = |port: InputPort| InputPort::new(node(port.node_id), port.port);
        let output = |port: OutputPort| OutputPort::new(node(port.node_id), port.port);
        let subscription = |subscription: Subscription| {
            Subscription::new(
                EventPort::new(node(subscription.event.node_id), subscription.event.event),
                TriggerPort {
                    node_id: node(subscription.trigger.node_id),
                    ..subscription.trigger
                },
            )
        };
        let mut wiring = Wiring::default();
        for (port, binding) in self.wiring.bindings() {
            let binding = match binding {
                Binding::Wire(source) => Binding::Wire(output(*source)),
                constant @ Binding::Const(_) => constant.clone(),
            };
            wiring.bind(input(port), binding);
        }
        for held in self.wiring.subscriptions() {
            wiring.subscribe(subscription(held));
        }
        let mut ghost_wiring = GhostWiring::default();
        for (port, ghost) in self.ghost_wiring.bindings() {
            let mut ghost = ghost.clone();
            if let GhostSource::Wire { output: source, .. } = &mut ghost.source {
                *source = output(*source);
            }
            ghost_wiring.bind(input(port), ghost);
        }
        for (held, ghost) in self.ghost_wiring.subscriptions() {
            ghost_wiring.subscribe(subscription(held), ghost.clone());
        }
        let fragment = Self {
            nodes: self
                .nodes
                .into_iter()
                .map(|held| FragmentNode {
                    node_id: node(held.node_id),
                    ..held
                })
                .collect(),
            wiring,
            ghost_wiring,
            ties: self
                .ties
                .into_iter()
                .map(|(tie, placed)| (ties[&tie], placed))
                .collect(),
            routes: self
                .routes
                .into_iter()
                .map(|(wire, route)| {
                    let wire = match wire {
                        WireKey::Data(held) => WireKey::Data(DataWire {
                            output: output(held.output),
                            input: input(held.input),
                        }),
                        WireKey::Event(held) => WireKey::Event(subscription(held)),
                    };
                    (wire, Route::new(route.iter().map(|tie| ties[tie])))
                })
                .collect(),
        };
        Remapped { fragment, nodes }
    }

    /// The edits that add this fragment `offset` from where it sits, and select it: each node with
    /// its constants and wires from outside, then the wires once every node exists, those into a
    /// node before those into what feeds it, the subscriptions, the ghosts, the ties with their
    /// routes, and the selection. Empty for a fragment of no node.
    pub(crate) fn into_intents(self, offset: Vec2) -> Vec<GraphIntent> {
        if self.nodes.is_empty() {
            return Vec::new();
        }
        let selection = self.items();
        let inside: HashSet<NodeId> = self.node_ids().collect();
        let mut wires: Vec<DataWire> = Vec::new();
        let mut intents: Vec<GraphIntent> = Vec::with_capacity(self.nodes.len());
        for held in self.nodes {
            let mut bindings = Wiring::default();
            for (input, binding) in self.wiring.bindings_on(held.node_id) {
                match *binding {
                    Binding::Wire(output) if inside.contains(&output.node_id) => {
                        wires.push(DataWire { output, input });
                    }
                    Binding::Wire(_) | Binding::Const(_) => bindings.bind(input, binding.clone()),
                }
            }
            intents.push(GraphIntent::AddNode {
                pos: held.pos + offset,
                node_id: held.node_id,
                node: held.node,
                bindings,
            });
        }
        let binding_order = binding_order(&selection, &wires);
        wires.sort_by_key(|wire| binding_order[&wire.input.node_id]);
        intents.extend(wires.into_iter().map(|wire| GraphIntent::KeepInput {
            input: wire.input,
            to: InputState::Live(Binding::Wire(wire.output)),
        }));
        intents.extend(self.wiring.subscriptions().map(|subscription| {
            GraphIntent::KeepSubscription {
                subscription,
                to: SubscriptionState::Live,
            }
        }));
        intents.extend(
            self.ghost_wiring
                .bindings()
                .map(|(input, ghost)| GraphIntent::KeepInput {
                    input,
                    to: InputState::Ghost(ghost.clone()),
                }),
        );
        intents.extend(
            self.ghost_wiring
                .subscriptions()
                .map(|(subscription, ghost)| GraphIntent::KeepSubscription {
                    subscription,
                    to: SubscriptionState::Ghost(ghost.clone()),
                }),
        );
        let mut made = BTreeSet::new();
        for (tie, placed) in self.ties {
            // A tie joins each route behind the ties already made on it.
            let wires = self
                .routes
                .iter()
                .filter(|(_, route)| route.contains(tie))
                .map(|(&wire, route)| RouteInsert {
                    wire,
                    at: route
                        .iter()
                        .take_while(|&&step| step != tie)
                        .filter(|step| made.contains(*step))
                        .count(),
                })
                .collect();
            intents.push(GraphIntent::TieWires {
                tie,
                pos: placed.pos + offset,
                wires,
            });
            if let TieAngle::Pinned(_) = placed.angle {
                intents.push(GraphIntent::SetTieAngle {
                    tie,
                    angle: placed.angle,
                });
            }
            made.insert(tie);
        }
        intents.push(GraphIntent::SetSelection { to: selection });
        intents
    }
}

/// The place of each node of `items` in an order where it comes before every node that feeds it by
/// one of `wires`, as Kahn's algorithm finds it. They close no loop: a document holds none, and a
/// paste reads a clip's first ([`Entered`](crate::core::edit::bring_in::Entered)).
fn binding_order(items: &BTreeSet<ItemId>, wires: &[DataWire]) -> HashMap<NodeId, usize> {
    let mut unplaced_readers: HashMap<NodeId, usize> = HashMap::new();
    let mut producers: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for wire in wires {
        *unplaced_readers.entry(wire.output.node_id).or_default() += 1;
        producers
            .entry(wire.input.node_id)
            .or_default()
            .push(wire.output.node_id);
    }
    let mut order: Vec<NodeId> = items
        .iter()
        .filter_map(|item| item.node())
        .filter(|node_id| !unplaced_readers.contains_key(node_id))
        .collect();
    let mut next = 0;
    while let Some(node_id) = order.get(next) {
        for &producer in producers.get(node_id).into_iter().flatten() {
            let readers = unplaced_readers
                .get_mut(&producer)
                .expect("each producer has a reader");
            *readers -= 1;
            if *readers == 0 {
                order.push(producer);
            }
        }
        next += 1;
    }
    order.into_iter().zip(0..).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use glam::Vec2;
    use scenarium::{Binding, GraphId, InputPort, InputState, NodeId, OutputPort, PortId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tie::TieId;
    use crate::core::document::wire_key::{DataWire, WireKey};
    use crate::core::edit::fragment::Fragment;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
    use crate::core::edit::graph_intent::route_insert::RouteInsert;

    /// `a → b → c` and `a → c`, stacked in that order, bind `c`'s inputs before `b`'s, so no bind
    /// has a producer that is fed yet.
    #[test]
    fn a_node_is_bound_before_what_feeds_it() {
        let mut fixture = DocumentFixture::default();
        let [a, b, c] = [0.0, 200.0, 400.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
        let wire = |from: NodeId, to: NodeId, input: u32| DataWire {
            output: OutputPort::new(from, PortId::new(1)),
            input: InputPort::new(to, PortId::new(input)),
        };
        let (ab, ac, bc) = (wire(a, b, 1), wire(a, c, 1), wire(b, c, 2));
        for held in [ab, ac, bc] {
            fixture.wire(held.output, held.input);
        }
        let fragment = Fragment::capture(
            &fixture.document,
            GraphId::Main,
            &fixture.library,
            &[a, b, c].map(ItemId::Node).into(),
            IncomingWires::Drop,
        );
        let bound: Vec<DataWire> = fragment
            .into_intents(Vec2::ZERO)
            .into_iter()
            .filter_map(|intent| match intent {
                GraphIntent::KeepInput {
                    input,
                    to: InputState::Live(Binding::Wire(output)),
                } => Some(DataWire { output, input }),
                _ => None,
            })
            .collect();
        assert_eq!(bound, [ac, bc, ab]);
    }

    /// Two wired nodes and the tie on their wire, captured, remapped and landed `offset` away:
    /// fresh ids go to the nodes back to front, then the tie.
    #[test]
    fn a_fragment_lands_its_wire_and_tie_between_the_new_ids() {
        let mut fixture = DocumentFixture::default();
        let (a_at, b_at, tie_at) = (Vec2::ZERO, Vec2::new(200.0, 0.0), Vec2::new(100.0, 10.0));
        let a = fixture.node_at(a_at);
        let b = fixture.node_at(b_at);
        let wire = fixture.wire(
            OutputPort::new(a, PortId::new(1)),
            InputPort::new(b, PortId::new(1)),
        );
        fixture.tie(tie_at, [wire]);
        let selected = BTreeSet::from([ItemId::Node(a), ItemId::Node(b)]);
        let mut next = 10;
        let fragment = Fragment::capture(
            &fixture.document,
            GraphId::Main,
            &fixture.library,
            &selected,
            IncomingWires::Drop,
        )
        .remap(|| {
            next += 1;
            next
        })
        .fragment;

        // `b` lies in front of `a`; the tie takes the id after both nodes'.
        let [new_a, new_b] = [11, 12].map(NodeId::from_u128);
        let new_tie = TieId::from_u128(13);
        let offset = Vec2::new(32.0, 32.0);
        let cloned = DataWire {
            output: OutputPort::new(new_a, PortId::new(1)),
            input: InputPort::new(new_b, PortId::new(1)),
        };
        let intents = fragment.into_intents(offset);
        let added: Vec<(NodeId, Vec2)> = intents
            .iter()
            .filter_map(|intent| match intent {
                GraphIntent::AddNode { node_id, pos, .. } => Some((*node_id, *pos)),
                _ => None,
            })
            .collect();
        assert_eq!(added, [(new_a, a_at + offset), (new_b, b_at + offset)]);
        assert!(matches!(
            &intents[2..],
            [
                GraphIntent::KeepInput {
                    input,
                    to: InputState::Live(Binding::Wire(output)),
                },
                GraphIntent::TieWires { tie, pos, wires },
                GraphIntent::SetSelection { to },
            ] if *input == cloned.input
                && *output == cloned.output
                && *tie == new_tie
                && *pos == tie_at + offset
                && *wires == [RouteInsert { wire: WireKey::Data(cloned), at: 0 }]
                && *to == BTreeSet::from([
                    ItemId::Node(new_a),
                    ItemId::Node(new_b),
                    ItemId::Tie(new_tie),
                ])
        ));
    }
}
