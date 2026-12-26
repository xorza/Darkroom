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

use std::collections::{BTreeSet, HashMap};

use glam::Vec2;
use scenarium::{
    Binding, CompoundId, ConstValue, EventPort, GhostBinding, GhostSource, GhostSubscription,
    Graph as CoreGraph, GraphId, InputPort, InputState, Library, Node, NodeId, OutputPort,
    Subscription, SubscriptionState, TriggerPort, Wiring,
};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::item_id::ItemId;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::core::edit::unwired;

/// A set of nodes of one graph with the wires, subscriptions and ties among them: [`Self::capture`]
/// reads them out of the document, [`Self::remap`] gives them fresh ids, and
/// [`Self::into_intents`] lands them as the edits that add them.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fragment {
    /// Back to front, as each lands in front of those before it.
    nodes: Vec<FragmentNode>,
    /// Each wire from one node of the fragment into another.
    wires: Vec<DataWire>,
    /// Each subscription of a node of the fragment that it keeps, in the graph's order: to an
    /// emitter inside it, or one outside that [`IncomingWires::Keep`] keeps.
    subscriptions: Vec<Subscription>,
    /// Each ghost on an input of a node it holds: a constant, a wire from another of its nodes, or
    /// one from outside that [`IncomingWires::Keep`] keeps.
    ghost_bindings: Vec<(InputPort, GhostBinding)>,
    /// Each ghost subscription of a node it holds, as [`Self::subscriptions`] holds the live ones.
    ghost_subscriptions: Vec<(Subscription, GhostSubscription)>,
    ties: Vec<FragmentTie>,
    routes: Vec<FragmentRoute>,
}

/// A node of a [`Fragment`] with its place and the bindings its inputs start with: each
/// constant, and each wire from outside as the capture's [`IncomingWires`] left it. No
/// subscription.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FragmentNode {
    node_id: NodeId,
    node: Node,
    pos: Vec2,
    bindings: Wiring,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FragmentTie {
    tie: TieId,
    placed: Tie,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FragmentRoute {
    wire: WireKey,
    ties: Vec<TieId>,
}

/// The nodes of `items` a copy or a collapse takes: `graph`'s nodes, but for a ghost node, as a copy
/// of a node that cannot run has little use, and a boundary node, as a compound holds one of each
/// side.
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
        let mut fragment = Self {
            nodes: Vec::with_capacity(inside.len()),
            wires: Vec::new(),
            subscriptions: Vec::new(),
            ghost_bindings: Vec::new(),
            ghost_subscriptions: Vec::new(),
            ties: Vec::new(),
            routes: Vec::new(),
        };
        let placement = |node_id: NodeId| {
            view.node_placements
                .get(&node_id)
                .expect("the view places every node the graph holds")
        };
        let mut stacked: Vec<NodeId> = inside.iter().copied().collect();
        stacked.sort_unstable_by_key(|&node_id| (placement(node_id).z, node_id));
        for node_id in stacked {
            let node = held.find(node_id).expect("`inside` holds graph nodes");
            let mut bindings = Wiring::default();
            for (port, binding) in held.wiring().bindings_on(node_id) {
                let binding = match binding {
                    Binding::Wire(source) if inside.contains(&source.node_id) => {
                        fragment.wires.push(DataWire {
                            output: *source,
                            input: port,
                        });
                        continue;
                    }
                    Binding::Wire(source) => match incoming {
                        IncomingWires::Keep => Some(Binding::Wire(*source)),
                        IncomingWires::Drop => unwired::binding(held, scope, port),
                    },
                    Binding::Const(_) => Some(binding.clone()),
                };
                if let Some(binding) = binding {
                    bindings.bind(port, binding);
                }
            }
            for (port, ghost) in held.ghost_wiring().bindings_on(node_id) {
                let dropped = incoming == IncomingWires::Drop
                    && ghost
                        .output()
                        .is_some_and(|source| !inside.contains(&source.node_id));
                if !dropped {
                    fragment.ghost_bindings.push((port, ghost.clone()));
                } else if let Some(default) = unwired::binding(held, scope, port) {
                    bindings.bind(port, default);
                }
            }
            fragment.nodes.push(FragmentNode {
                node_id,
                node: node.clone(),
                pos: placement(node_id).pos,
                bindings,
            });
        }
        let copied = |subscription: Subscription| {
            inside.contains(&subscription.trigger.node_id)
                && (incoming == IncomingWires::Keep || inside.contains(&subscription.event.node_id))
        };
        fragment.subscriptions = held
            .wiring()
            .subscriptions()
            .filter(|&subscription| copied(subscription))
            .collect();
        fragment.ghost_subscriptions = held
            .ghost_wiring()
            .subscriptions()
            .filter(|&(subscription, _)| copied(subscription))
            .map(|(subscription, ghost)| (subscription, ghost.clone()))
            .collect();
        fragment.ties = view
            .ties_within(|node_id| inside.contains(&node_id))
            .into_iter()
            .map(|tie| FragmentTie {
                tie,
                placed: view.ties[&tie],
            })
            .collect();
        let captured: BTreeSet<TieId> = fragment.ties.iter().map(|tie| tie.tie).collect();
        // A tie that also holds a wire leaving the set is not captured, so its step drops out.
        fragment.routes = view
            .routes
            .iter()
            .filter_map(|(&wire, route)| {
                let ties: Vec<TieId> = route
                    .iter()
                    .copied()
                    .filter(|tie| captured.contains(tie))
                    .collect();
                (!ties.is_empty()).then_some(FragmentRoute { wire, ties })
            })
            .collect();
        fragment
    }

    pub(crate) fn placed(&self) -> impl Iterator<Item = CompoundId> + '_ {
        let mut seen = BTreeSet::new();
        self.nodes
            .iter()
            .filter_map(|node| node.node.compound())
            .filter(move |&id| seen.insert(id))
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

    /// Whether each of its routes runs through ties it holds, as a capture's do and one from
    /// outside may not.
    pub(crate) fn is_whole(&self) -> bool {
        let ties: BTreeSet<TieId> = self.ties.iter().map(|tie| tie.tie).collect();
        self.routes
            .iter()
            .flat_map(|route| &route.ties)
            .all(|tie| ties.contains(tie))
    }

    /// Each constant an input of its nodes holds, live or a ghost.
    pub(crate) fn constants(&self) -> impl Iterator<Item = &ConstValue> {
        let live = self
            .nodes
            .iter()
            .flat_map(|node| node.bindings.bindings())
            .filter_map(|(_, binding)| match binding {
                Binding::Const(value) => Some(value),
                Binding::Wire(_) => None,
            });
        live.chain(
            self.ghost_bindings
                .iter()
                .filter_map(|(_, ghost)| match &ghost.source {
                    GhostSource::Const(value) => Some(value),
                    GhostSource::Wire { .. } => None,
                }),
        )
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
        let ties = self.ties.iter().map(|tie| ItemId::Tie(tie.tie));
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
            .iter()
            .map(|tie| (tie.tie, TieId::from_u128(fresh())))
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
        let wire = |wire: DataWire| DataWire {
            output: output(wire.output),
            input: input(wire.input),
        };
        let fragment = Self {
            nodes: self
                .nodes
                .into_iter()
                .map(|fragment_node| FragmentNode {
                    node_id: node(fragment_node.node_id),
                    bindings: {
                        let mut bindings = Wiring::default();
                        for (port, binding) in fragment_node.bindings.bindings() {
                            bindings.bind(input(port), binding.clone());
                        }
                        bindings
                    },
                    ..fragment_node
                })
                .collect(),
            wires: self.wires.into_iter().map(wire).collect(),
            subscriptions: self.subscriptions.into_iter().map(subscription).collect(),
            ghost_bindings: self
                .ghost_bindings
                .into_iter()
                .map(|(port, ghost)| {
                    let source = match ghost.source {
                        GhostSource::Wire {
                            output: held,
                            saved,
                        } => GhostSource::Wire {
                            output: output(held),
                            saved,
                        },
                        constant @ GhostSource::Const(_) => constant,
                    };
                    (input(port), GhostBinding { source, ..ghost })
                })
                .collect(),
            ghost_subscriptions: self
                .ghost_subscriptions
                .into_iter()
                .map(|(held, ghost)| (subscription(held), ghost))
                .collect(),
            ties: self
                .ties
                .into_iter()
                .map(|tie| FragmentTie {
                    tie: ties[&tie.tie],
                    ..tie
                })
                .collect(),
            routes: self
                .routes
                .into_iter()
                .map(|route| FragmentRoute {
                    wire: match route.wire {
                        WireKey::Data(data) => WireKey::Data(wire(data)),
                        WireKey::Event(event) => WireKey::Event(subscription(event)),
                    },
                    ties: route.ties.iter().map(|tie| ties[tie]).collect(),
                })
                .collect(),
        };
        Remapped { fragment, nodes }
    }

    /// The edits that add this fragment `offset` from where it sits, and select it: each node with
    /// its bindings, then the wires once every node exists, those into a node before those into
    /// what feeds it, the subscriptions, the ghosts, the ties with their routes, and the selection.
    /// Empty for a fragment of no node.
    pub(crate) fn into_intents(self, offset: Vec2) -> Vec<GraphIntent> {
        if self.nodes.is_empty() {
            return Vec::new();
        }
        let selection = self.items();
        let binding_order = self.binding_order();
        let mut wires = self.wires;
        // A node on a loop, which a clip from outside may hold, has no place: the bind that closes
        // it is refused.
        wires.sort_by_key(|wire| {
            binding_order
                .get(&wire.input.node_id)
                .map_or(usize::MAX, |&place| place)
        });
        let mut intents: Vec<GraphIntent> = self
            .nodes
            .into_iter()
            .map(|node| GraphIntent::AddNode {
                pos: node.pos + offset,
                node_id: node.node_id,
                node: node.node,
                bindings: node.bindings,
            })
            .collect();
        intents.extend(wires.into_iter().map(|wire| GraphIntent::SetInput {
            input: wire.input,
            to: Some(Binding::Wire(wire.output)),
        }));
        intents.extend(self.subscriptions.into_iter().map(|subscription| {
            GraphIntent::SetSubscription {
                subscription,
                to: true,
            }
        }));
        intents.extend(self.ghost_bindings.into_iter().map(|(input, ghost)| {
            GraphIntent::KeepInput {
                input,
                to: InputState::Ghost(ghost),
            }
        }));
        intents.extend(
            self.ghost_subscriptions
                .into_iter()
                .map(|(subscription, ghost)| GraphIntent::KeepSubscription {
                    subscription,
                    to: SubscriptionState::Ghost(ghost),
                }),
        );
        let mut made = BTreeSet::new();
        for FragmentTie { tie, placed } in self.ties {
            // A tie joins each route behind the ties already made on it.
            let wires = self
                .routes
                .iter()
                .filter_map(|route| {
                    let idx = route.ties.iter().position(|&step| step == tie)?;
                    Some(RouteInsert {
                        wire: route.wire,
                        at: route.ties[..idx]
                            .iter()
                            .filter(|step| made.contains(*step))
                            .count(),
                    })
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

    /// The place of each node in an order where it comes before every node that feeds it, as Kahn's
    /// algorithm finds it. One on a loop of wires, or feeding one, has none.
    fn binding_order(&self) -> HashMap<NodeId, usize> {
        let mut unplaced_readers: HashMap<NodeId, usize> = HashMap::new();
        let mut producers: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for wire in &self.wires {
            *unplaced_readers.entry(wire.output.node_id).or_default() += 1;
            producers
                .entry(wire.input.node_id)
                .or_default()
                .push(wire.output.node_id);
        }
        let mut order: Vec<NodeId> = self
            .node_ids()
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
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use glam::Vec2;
    use scenarium::{Binding, GraphId, InputPort, NodeId, OutputPort, PortId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tie::TieId;
    use crate::core::document::wire_key::{DataWire, WireKey};
    use crate::core::edit::fragment::Fragment;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
    use crate::core::edit::graph_intent::route_insert::RouteInsert;

    /// `a → b → c` and `a → c`, stacked in that order, bind `c`'s inputs before `b`'s, so no bind
    /// has a producer that is fed yet. With `c → a` on top, as only a clip from outside holds it,
    /// every wire still comes, for the bind to refuse the one that closes the loop.
    #[test]
    fn a_node_is_bound_before_what_feeds_it() {
        let mut fixture = DocumentFixture::default();
        let [a, b, c] = [0.0, 200.0, 400.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
        let wire = |from: NodeId, to: NodeId, input: u32| DataWire {
            output: OutputPort::new(from, PortId::new(1)),
            input: InputPort::new(to, PortId::new(input)),
        };
        let (ab, ac, bc, ca) = (wire(a, b, 1), wire(a, c, 1), wire(b, c, 2), wire(c, a, 1));
        for held in [ab, ac, bc] {
            fixture.wire(held.output, held.input);
        }
        let capture = || {
            Fragment::capture(
                &fixture.document,
                GraphId::Main,
                &fixture.library,
                &[a, b, c].map(ItemId::Node).into(),
                IncomingWires::Drop,
            )
        };
        let bound = |fragment: Fragment| -> Vec<DataWire> {
            fragment
                .into_intents(Vec2::ZERO)
                .into_iter()
                .filter_map(|intent| match intent {
                    GraphIntent::SetInput {
                        input,
                        to: Some(Binding::Wire(output)),
                    } => Some(DataWire { output, input }),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(bound(capture()), [ac, bc, ab]);

        let mut looped = capture();
        looped.wires.insert(0, ca);
        assert_eq!(bound(looped), [ca, ab, ac, bc]);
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
                GraphIntent::SetInput {
                    input,
                    to: Some(Binding::Wire(output)),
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
