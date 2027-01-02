//! Collapse and Expand: a selection turned into a new compound and one node of it, and one
//! instance's nodes put back in its graph.
//!
//! - **Collapse and Expand are each a [`Plan`] of ordinary edits**, so each lands whole, as one
//!   history entry, or not at all. As Blender's Make Group and Ungroup. Refused: a step of
//!   their own, which would repeat what adding, removing and wiring nodes already record.
//! - **One port per source a crossing wire reads, of the source's type**, declared as the inputs it
//!   feeds ([`exposed_input`](crate::core::edit::port_edit::exposed_input)), and one per inside
//!   output an outside consumer reads: inputs that share a source share its port.
//! - **A collapse is refused when the selection would feed itself**: a wire leaves it and a later
//!   one returns, through a node the refusal names. Refused: collapsing anyway, which leaves a
//!   graph no compile accepts.
//! - **A collapse is refused when a ghost crosses the selection**, as for a subscription, since no
//!   port can carry it. Refused: leaving the ghost out, which loses wiring in silence.
//! - **An expand joins what crosses the boundary**: a wire through it is live when both its legs
//!   are, else a ghost, so a constant an inner input refuses stays as a ghost. Refused: dropping
//!   it and counting the loss.
//! - **A disabled instance hands on nothing that only passes through it**, as the compile reads it:
//!   its consumer keeps the declared default, as when the instance is deleted. A wire from a node
//!   that was inside stays, as that node is placed disabled. Refused: a ghost, which the next load
//!   makes live again.
//! - **A collapse keeps the nodes' ids** inside the new definition; an expand mints fresh ones,
//!   as its nodes join a graph that may hold them already.
//! - **Collapse and Expand are inverses**, as Blender's Make Group and Ungroup and ComfyUI's
//!   convert and unpack.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::Vec2;
use scenarium::{
    Binding, Boundary, Compound, CompoundId, EventPort, GhostBinding, GhostSource,
    GhostSubscription, Graph as CoreGraph, GraphId, InputDecl, InputPort, InputState, Interface,
    Library, Node, NodeId, Numbered, OutputDecl, OutputPort, PortId, Ports, SavedEvent,
    Subscription, SubscriptionState, TriggerPort, Wiring,
};
use thiserror::Error;

use crate::core::document::Document;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::item_id::ItemId;
use crate::core::document::reach;
use crate::core::document::wire_key::WireKey;
use crate::core::edit::compound_intent::{CompoundIntent, NewCompound};
use crate::core::edit::fragment;
use crate::core::edit::fragment::{Fragment, Remapped};
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::plan::Plan;
use crate::core::edit::port_edit;

/// How far left of the selection the new `Inputs` node sits, and right its `Outputs`, in canvas
/// units.
const BOUNDARY_GAP: f32 = 240.0;

/// Why a selection does not collapse.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub(crate) enum CollapseRefusal {
    #[error("the selection would feed itself through {name:?}")]
    FeedsItself { node: NodeId, name: String },
    /// A subscription joins a node of the selection and one outside it; a collapse makes data
    /// ports alone.
    #[error("{name:?} is subscribed across the selection's edge")]
    SubscriptionCrosses { node: NodeId, name: String },
    /// A ghost wire or a ghost subscription joins a node of the selection and one outside it.
    #[error("{name:?} keeps a wire across the selection that its graph cannot hold")]
    GhostCrosses { node: NodeId, name: String },
}

/// One port of the new interface.
#[derive(Debug)]
struct Crossing {
    source: OutputPort,
    /// Top to bottom for a port that comes in.
    consumers: Vec<InputPort>,
}

/// Where a port is on the canvas: its node's place, and its own in the node's list.
#[derive(Clone, Copy, Debug)]
struct PortPlace {
    node: Vec2,
    idx: usize,
}

impl PortPlace {
    /// Down the canvas, then across, then down the node.
    fn reading_order(self, other: Self) -> Ordering {
        let down = self.node.y.total_cmp(&other.node.y);
        down.then(self.node.x.total_cmp(&other.node.x))
            .then(self.idx.cmp(&other.idx))
    }
}

/// Plan collapsing the graph nodes of `selection` in `graph` into a new compound and one instance
/// of it; `None` when the selection holds no graph node. A boundary node and a ghost node in the
/// selection stay where they are. Whether the document takes it is the plan's commit to say.
pub(crate) fn collapse(
    document: &Document,
    graph: GraphId,
    library: &Library,
    selection: &BTreeSet<ItemId>,
) -> Option<Result<Plan, CollapseRefusal>> {
    let held = document.graphs.graph(graph);
    let inside: BTreeSet<NodeId> = fragment::movable(held, selection).collect();
    if inside.is_empty() {
        return None;
    }
    let scope = document.graphs.scope(library, graph);
    let name = |node_id: NodeId| {
        document
            .node_name(library, graph, node_id)
            .expect("a crossing names a held node")
            .to_owned()
    };
    // The end outside of an edge with one end in the selection.
    let outside_end = |[from, to]: [NodeId; 2]| match (inside.contains(&from), inside.contains(&to))
    {
        (true, false) => Some(to),
        (false, true) => Some(from),
        (true, true) | (false, false) => None,
    };
    for subscription in held.wiring().subscriptions() {
        if let Some(node) = outside_end(WireKey::Event(subscription).ends()) {
            return Some(Err(CollapseRefusal::SubscriptionCrosses {
                node,
                name: name(node),
            }));
        }
    }
    let crossing =
        WireKey::of_ghosts(held.ghost_wiring()).filter_map(|edge| outside_end(edge.ends()));
    if let Some(node) = crossing.min() {
        return Some(Err(CollapseRefusal::GhostCrosses {
            node,
            name: name(node),
        }));
    }
    if let Some(node) = feeds_itself(document, graph, &inside) {
        return Some(Err(CollapseRefusal::FeedsItself {
            node,
            name: name(node),
        }));
    }

    let mut incoming: Vec<Crossing> = Vec::new();
    let mut outgoing: Vec<Crossing> = Vec::new();
    for (input, source) in held.wiring().wires() {
        let crossing = match (
            inside.contains(&source.node_id),
            inside.contains(&input.node_id),
        ) {
            (false, true) => &mut incoming,
            (true, false) => &mut outgoing,
            _ => continue,
        };
        match crossing
            .iter_mut()
            .find(|crossing| crossing.source == source)
        {
            Some(crossing) => crossing.consumers.push(input),
            None => crossing.push(Crossing {
                source,
                consumers: vec![input],
            }),
        }
    }

    let output_decl = |port: OutputPort| -> &OutputDecl {
        scope
            .decl(held.find(port.node_id).expect("a wire reads a graph node"))
            .ports()
            .output(port.port)
            .expect("a wire reads a declared output")
    };
    let input_decl = |port: InputPort| -> &InputDecl {
        scope
            .decl(held.find(port.node_id).expect("a wire feeds a graph node"))
            .ports()
            .input(port.port)
            .expect("a wire feeds a declared input")
    };
    // Ports read down the canvas as the wires that made them do, so those do not cross.
    let view = document.view(graph);
    let place = |node_id: NodeId, port: Option<usize>| PortPlace {
        node: view.node_placements[&node_id].pos,
        idx: port.expect("a wire joins declared ports"),
    };
    let consumer_place = |port: InputPort| {
        let node = held.find(port.node_id).expect("a wire feeds a graph node");
        let inputs = &scope.decl(node).ports().inputs;
        place(
            port.node_id,
            inputs.iter().position(|input| input.id == port.port),
        )
    };
    let source_place = |port: OutputPort| {
        let node = held.find(port.node_id).expect("a wire reads a graph node");
        let outputs = &scope.decl(node).ports().outputs;
        place(
            port.node_id,
            outputs.iter().position(|output| output.id == port.port),
        )
    };
    for crossing in &mut incoming {
        crossing
            .consumers
            .sort_by(|&a, &b| consumer_place(a).reading_order(consumer_place(b)));
    }
    incoming.sort_by(|a, b| {
        consumer_place(a.consumers[0]).reading_order(consumer_place(b.consumers[0]))
    });
    outgoing.sort_by(|a, b| source_place(a.source).reading_order(source_place(b.source)));
    let port_id = |idx: usize| PortId::new(idx as u32 + 1);
    let interface = Interface::new(Ports {
        inputs: incoming
            .iter()
            .enumerate()
            .map(|(idx, crossing)| {
                let data_type = output_decl(crossing.source).data_type;
                let consumers: Vec<&InputDecl> = crossing
                    .consumers
                    .iter()
                    .map(|&port| input_decl(port))
                    .collect();
                Numbered::new(
                    port_id(idx),
                    port_edit::exposed_input(data_type, &consumers),
                )
            })
            .collect(),
        outputs: outgoing
            .iter()
            .enumerate()
            .map(|(idx, crossing)| {
                Numbered::new(port_id(idx), output_decl(crossing.source).clone())
            })
            .collect(),
    });

    let poss: Vec<Vec2> = inside
        .iter()
        .map(|node_id| view.node_placements[node_id].pos)
        .collect();
    let min = poss.iter().copied().fold(Vec2::INFINITY, Vec2::min);
    let max = poss.iter().copied().fold(Vec2::NEG_INFINITY, Vec2::max);
    let centroid = centroid(&poss).expect("the selection holds a node");

    let id = CompoundId::unique();
    let compound = Compound::new(document.free_compound_name("Compound", None), interface);
    let inputs_node = compound.graph.inputs_node();
    let outputs_node = compound.graph.outputs_node();
    let mut side = CompoundSide::new(&compound.graph);
    for (node_id, x) in [
        (inputs_node, min.x - BOUNDARY_GAP),
        (outputs_node, max.x + BOUNDARY_GAP),
    ] {
        side.view
            .node_placements
            .get_mut(&node_id)
            .expect("a new definition places its boundary nodes")
            .pos = reach::reachable(Vec2::new(x, centroid.y));
    }
    let instance = Node::instance(id);

    let items: BTreeSet<ItemId> = inside.iter().copied().map(ItemId::Node).collect();
    let fragment = Fragment::capture(document, graph, library, &items, IncomingWires::Drop);
    let mut inside_intents = fragment.into_intents(Vec2::ZERO);
    for (idx, crossing) in incoming.iter().enumerate() {
        for &consumer in &crossing.consumers {
            inside_intents.push(GraphIntent::SetInput {
                input: consumer,
                to: Some(Binding::Wire(OutputPort::new(inputs_node, port_id(idx)))),
            });
        }
    }
    for (idx, crossing) in outgoing.iter().enumerate() {
        inside_intents.push(GraphIntent::SetInput {
            input: InputPort::new(outputs_node, port_id(idx)),
            to: Some(Binding::Wire(crossing.source)),
        });
    }

    let instance_id = NodeId::unique();
    let mut outside: Vec<GraphIntent> = inside
        .iter()
        .map(|&node_id| GraphIntent::RemoveNode { node_id })
        .collect();
    outside.push(GraphIntent::AddNode {
        pos: centroid,
        node_id: instance_id,
        node: instance,
        bindings: {
            let mut bindings = Wiring::default();
            for (idx, crossing) in incoming.iter().enumerate() {
                bindings.bind(
                    InputPort::new(instance_id, port_id(idx)),
                    Binding::Wire(crossing.source),
                );
            }
            bindings
        },
    });
    for (idx, crossing) in outgoing.iter().enumerate() {
        for &consumer in &crossing.consumers {
            outside.push(GraphIntent::SetInput {
                input: consumer,
                to: Some(Binding::Wire(OutputPort::new(instance_id, port_id(idx)))),
            });
        }
    }
    outside.push(GraphIntent::SetSelection {
        to: BTreeSet::from([ItemId::Node(instance_id)]),
    });

    let mut plan = Plan::default();
    plan.compound(CompoundIntent::Add(Box::new(NewCompound {
        id,
        compound,
        side,
        library: None,
        ghosted: 0,
    })));
    plan.graph(GraphId::Compound(id), inside_intents);
    plan.graph(graph, outside);
    Some(Ok(plan))
}

/// Put the nodes of `instance`'s compound back in `graph` in its place, under fresh ids, each
/// disabled where the instance is. A wire or a subscription through the compound's boundary joins
/// its two legs, the outer one on the instance and the inner one on a boundary node
/// ([`Expansion`]); a disabled instance hands on nothing that only passes through it, as the compile
/// reads it. The boundary nodes, the ghost nodes and the definition stay.
///
/// # Panics
/// If `graph` holds no instance `instance`.
pub(crate) fn expand(
    document: &Document,
    graph: GraphId,
    library: &Library,
    instance: NodeId,
) -> Plan {
    let held = document.graphs.graph(graph);
    let node = held
        .find(instance)
        .expect("an expand names a node of its graph");
    let compound = node.compound().expect("an expand names an instance");
    let inner_id = GraphId::Compound(compound);
    let inner = document.graphs.graph(inner_id);
    let items: BTreeSet<ItemId> = inner
        .iter()
        .map(|node| ItemId::Node(node.node_id))
        .collect();
    let mut fragment = Fragment::capture(document, inner_id, library, &items, IncomingWires::Drop);
    if node.disabled {
        fragment.disable();
    }
    let at = document.view(graph).node_placements[&instance].pos;
    let placements = &document.view(inner_id).node_placements;
    let poss: Vec<Vec2> = fragment
        .node_ids()
        .map(|node_id| placements[&node_id].pos)
        .collect();
    let offset = centroid(&poss).map_or(Vec2::ZERO, |centroid| at - centroid);
    let Remapped {
        fragment,
        nodes: fresh,
    } = fragment.remap(|| NodeId::unique().as_u128());
    let expansion = Expansion {
        held,
        instance,
        inner,
        fresh,
        disabled: node.disabled,
    };
    let mut plan = Plan::default();
    plan.graph(graph, [GraphIntent::RemoveNode { node_id: instance }]);
    plan.graph(graph, fragment.into_intents(offset));
    plan.graph(graph, expansion.joined_wires());
    plan.graph(graph, expansion.joined_subscriptions());
    plan
}

/// The mean of `poss`; `None` for none.
fn centroid(poss: &[Vec2]) -> Option<Vec2> {
    (!poss.is_empty()).then(|| poss.iter().copied().sum::<Vec2>() / poss.len() as f32)
}

/// What joins across the boundary of an instance being expanded: `held`, its graph; `inner`, its
/// compound's; and the id each inner node takes in `held`. A join is live when each of its legs
/// is, else a ghost, and it names no boundary node and not the instance.
#[derive(Debug)]
struct Expansion<'a> {
    held: &'a CoreGraph,
    instance: NodeId,
    inner: &'a CoreGraph,
    fresh: HashMap<NodeId, NodeId>,
    /// The instance is, so nothing passes through it.
    disabled: bool,
}

/// One end of a subscription through the boundary: the port it names after the expand, whether the
/// leg to it is live, and what a ghost of it saved.
#[derive(Debug)]
struct End<'a, P> {
    port: P,
    live: bool,
    saved: Option<&'a SavedEvent>,
}

/// An input a value crosses the boundary through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Crossed {
    /// The instance's input, which the `Inputs` node shows inside.
    In(PortId),
    /// The `Outputs` node's input, which the instance shows as an output.
    Out(PortId),
}

impl Expansion<'_> {
    fn is_inputs(&self, node_id: NodeId) -> bool {
        self.inner
            .find(node_id)
            .is_some_and(|node| node.boundary() == Some(Boundary::Inputs))
    }

    /// What the input `at` holds, followed through the boundary until it names a node `held` has
    /// after the expand, a constant or nothing.
    fn resolve(&self, mut at: Crossed) -> InputState {
        let outputs = self.inner.outputs_node();
        let mut legs_live = true;
        let mut seen: BTreeSet<Crossed> = BTreeSet::new();
        // Each port once: ghost wires may close a loop through the instance, which holds nothing.
        while seen.insert(at) {
            let state = match at {
                Crossed::In(port) => self.held.input_state(InputPort::new(self.instance, port)),
                Crossed::Out(port) => self.inner.input_state(InputPort::new(outputs, port)),
            };
            match (at, state.output()) {
                (Crossed::In(_), Some(output)) if output.node_id == self.instance => {
                    legs_live &= matches!(state, InputState::Live(_));
                    at = Crossed::Out(output.port);
                }
                (Crossed::Out(_), source)
                    if self.disabled
                        && !source
                            .is_some_and(|output| self.fresh.contains_key(&output.node_id)) =>
                {
                    return InputState::Unbound;
                }
                (Crossed::Out(_), Some(output)) if self.is_inputs(output.node_id) => {
                    legs_live &= matches!(state, InputState::Live(_));
                    at = Crossed::In(output.port);
                }
                // A ghost node inside is not placed.
                (Crossed::Out(_), Some(output)) if !self.fresh.contains_key(&output.node_id) => {
                    return InputState::Unbound;
                }
                (Crossed::Out(_), Some(_)) => return join(self.placed(state), legs_live),
                (Crossed::In(_), _) | (_, None) => return join(state, legs_live),
            }
        }
        InputState::Unbound
    }

    /// `state`, which reads a node inside, reading the node placed for it.
    fn placed(&self, state: InputState) -> InputState {
        let output = |output: OutputPort| OutputPort::new(self.fresh[&output.node_id], output.port);
        match state {
            InputState::Live(Binding::Wire(source)) => {
                InputState::Live(Binding::Wire(output(source)))
            }
            InputState::Ghost(GhostBinding {
                input,
                source:
                    GhostSource::Wire {
                        output: source,
                        saved,
                    },
            }) => InputState::Ghost(GhostBinding {
                input,
                source: GhostSource::Wire {
                    output: output(source),
                    saved,
                },
            }),
            state => state,
        }
    }

    /// Each input inside that reads the `Inputs` node, holding what the instance's input does,
    /// and each input that reads the instance, holding what the `Outputs` node's does. One an
    /// output feeds nothing into keeps the default the instance's removal left it on.
    fn joined_wires(&self) -> Vec<GraphIntent> {
        let entering = wires(self.inner)
            .filter(|(_, output, _)| self.is_inputs(output.node_id))
            .filter_map(|(input, output, leg)| {
                let input = InputPort::new(*self.fresh.get(&input.node_id)?, input.port);
                Some((input, self.resolve(Crossed::In(output.port)), leg))
            });
        let leaving = wires(self.held)
            .filter(|(input, output, _)| {
                output.node_id == self.instance && input.node_id != self.instance
            })
            .map(|(input, output, leg)| (input, self.resolve(Crossed::Out(output.port)), leg))
            .filter(|(_, state, _)| *state != InputState::Unbound);
        entering
            .chain(leaving)
            .map(|(input, state, leg)| {
                let mut to = join(state, leg.is_none());
                if let InputState::Ghost(ghost) = &mut to {
                    ghost.input = leg.and_then(|leg| leg.input.clone());
                }
                GraphIntent::KeepInput { input, to }
            })
            .collect()
    }

    /// Each emitter outside of the instance's trigger with each trigger inside that hears it, and
    /// each emitter inside of an interface event with each trigger outside that hears it. One that
    /// passes straight through a disabled instance joins nothing.
    fn joined_subscriptions(&self) -> Vec<GraphIntent> {
        let outputs = self.inner.outputs_node();
        let mut joined: BTreeMap<Subscription, SubscriptionState> = BTreeMap::new();
        for (inside, leg) in subscriptions(self.inner) {
            let Subscription { event, trigger } = inside;
            let enters = self.is_inputs(event.node_id);
            let leaves = trigger.node_id == outputs;
            // The fragment holds one that stays inside.
            if (!enters && !leaves) || (enters && leaves && self.disabled) {
                continue;
            }
            let emitters: Vec<End<'_, EventPort>> = if enters {
                subscriptions(self.held)
                    .filter(|(outside, _)| outside.trigger.node_id == self.instance)
                    .map(|(outside, ghost)| End {
                        port: outside.event,
                        live: ghost.is_none(),
                        saved: ghost.and_then(|ghost| ghost.event.as_ref()),
                    })
                    .collect()
            } else {
                let placed = self.fresh.get(&event.node_id).map(|&node_id| End {
                    port: EventPort { node_id, ..event },
                    live: true,
                    saved: leg.and_then(|ghost| ghost.event.as_ref()),
                });
                placed.into_iter().collect()
            };
            let subscribers: Vec<End<'_, TriggerPort>> = if leaves {
                let fired = EventPort::new(self.instance, trigger.trigger);
                subscriptions(self.held)
                    .filter(|(outside, _)| outside.event == fired)
                    .map(|(outside, ghost)| End {
                        port: outside.trigger,
                        live: ghost.is_none(),
                        saved: ghost.and_then(|ghost| ghost.trigger.as_ref()),
                    })
                    .collect()
            } else {
                let placed = self.fresh.get(&trigger.node_id).map(|&node_id| End {
                    port: TriggerPort { node_id, ..trigger },
                    live: true,
                    saved: leg.and_then(|ghost| ghost.trigger.as_ref()),
                });
                placed.into_iter().collect()
            };
            for emitter in &emitters {
                for subscriber in &subscribers {
                    let subscription = Subscription {
                        event: emitter.port,
                        trigger: subscriber.port,
                    };
                    let state = if emitter.live && leg.is_none() && subscriber.live {
                        SubscriptionState::Live
                    } else {
                        SubscriptionState::Ghost(GhostSubscription {
                            event: emitter.saved.cloned(),
                            trigger: subscriber.saved.cloned(),
                        })
                    };
                    let held = self.held.subscription_state(subscription);
                    if state == SubscriptionState::Live {
                        joined.insert(subscription, state);
                    } else if held == SubscriptionState::Absent {
                        joined.entry(subscription).or_insert(state);
                    }
                }
            }
        }
        joined
            .into_iter()
            .map(|(subscription, to)| GraphIntent::KeepSubscription { subscription, to })
            .collect()
    }
}

/// `state` as the next input reads it through a leg that is `live` or a ghost. The saved port of
/// the input it came off goes, as that port is left behind.
fn join(state: InputState, live: bool) -> InputState {
    match state {
        InputState::Live(binding) if !live => InputState::Ghost(GhostBinding::from(binding)),
        InputState::Ghost(ghost) => InputState::Ghost(GhostBinding {
            input: None,
            ..ghost
        }),
        state @ (InputState::Live(_) | InputState::Unbound) => state,
    }
}

/// Every wire of `graph`, live or ghost, with the ghost where it is one.
fn wires(
    graph: &CoreGraph,
) -> impl Iterator<Item = (InputPort, OutputPort, Option<&GhostBinding>)> {
    let live = graph
        .wiring()
        .wires()
        .map(|(input, output)| (input, output, None));
    let ghosts = graph
        .ghost_wiring()
        .bindings()
        .filter_map(|(input, ghost)| Some((input, ghost.output()?, Some(ghost))));
    live.chain(ghosts)
}

/// Every subscription of `graph`, live or ghost, with the ghost where it is one.
fn subscriptions(
    graph: &CoreGraph,
) -> impl Iterator<Item = (Subscription, Option<&GhostSubscription>)> {
    let live = graph
        .wiring()
        .subscriptions()
        .map(|subscription| (subscription, None));
    let ghosts = graph
        .ghost_wiring()
        .subscriptions()
        .map(|(subscription, ghost)| (subscription, Some(ghost)));
    live.chain(ghosts)
}

/// A node outside `inside` that both reads a node of it and feeds one, through any path of
/// wires: the node between a wire that leaves the selection and a later one that returns. The
/// least such id, so a refusal names the same node each time.
fn feeds_itself(document: &Document, graph: GraphId, inside: &BTreeSet<NodeId>) -> Option<NodeId> {
    let held = document.graphs.graph(graph);
    let mut consumers: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    let mut producers: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for (input, source) in held.wiring().wires() {
        consumers
            .entry(source.node_id)
            .or_default()
            .push(input.node_id);
        producers
            .entry(input.node_id)
            .or_default()
            .push(source.node_id);
    }
    let reach = |edges: &HashMap<NodeId, Vec<NodeId>>| {
        // A walk over the graph's nodes, each visited once: bounded by their count.
        let mut seen: BTreeSet<NodeId> = BTreeSet::new();
        let mut open: Vec<NodeId> = inside.iter().copied().collect();
        while let Some(node_id) = open.pop() {
            for &next in edges.get(&node_id).into_iter().flatten() {
                if !inside.contains(&next) && seen.insert(next) {
                    open.push(next);
                }
            }
        }
        seen
    };
    let downstream = reach(&consumers);
    let upstream = reach(&producers);
    downstream.intersection(&upstream).next().copied()
}

#[cfg(test)]
mod tests;
