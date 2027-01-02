//! [`WireKey`]: one wire of the graph, named by both of its ends.

use scenarium::{
    EventPort, GhostWiring, Graph as CoreGraph, InputPort, NodeId, NodeRemap, OutputPort, PortId,
    PortMap, Subscription, SubscriptionState, Wiring,
};
use serde::{Deserialize, Serialize};

/// One wire, data or event, by both of its ends: rewiring either end makes another key, so a route
/// kept for the old wire names no wire the graph holds. `crates/darkroom/AGENTS.md`, "Wire ties",
/// "A wire is both of its ends", holds the decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) enum WireKey {
    Data(DataWire),
    Event(Subscription),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DataWire {
    pub(crate) output: OutputPort,
    pub(crate) input: InputPort,
}

impl WireKey {
    /// Each wire of `wiring`, data wires first.
    pub(crate) fn of_wiring(wiring: &Wiring) -> impl Iterator<Item = Self> + '_ {
        let data = wiring
            .wires()
            .map(|(input, output)| Self::Data(DataWire { output, input }));
        data.chain(wiring.subscriptions().map(Self::Event))
    }

    /// [`Self::of_wiring`] for ghost wires.
    pub(crate) fn of_ghosts(ghosts: &GhostWiring) -> impl Iterator<Item = Self> + '_ {
        let data = ghosts
            .wires()
            .map(|(input, output)| Self::Data(DataWire { output, input }));
        data.chain(
            ghosts
                .subscriptions()
                .map(|(subscription, _)| Self::Event(subscription)),
        )
    }

    /// Each wire of `graph` with an end on `node_id`, live or a ghost.
    pub(crate) fn touching(graph: &CoreGraph, node_id: NodeId) -> impl Iterator<Item = Self> + '_ {
        let (live, ghosts) = (graph.wiring(), graph.ghost_wiring());
        let data = live.wires().chain(ghosts.wires());
        let events = ghosts.subscriptions().map(|(subscription, _)| subscription);
        let data = data
            .filter(move |(input, output)| input.node_id == node_id || output.node_id == node_id)
            .map(|(input, output)| Self::Data(DataWire { output, input }));
        let events = live
            .subscriptions()
            .chain(events)
            .filter(move |subscription| subscription.touches(|id| id == node_id))
            .map(Self::Event);
        data.chain(events)
    }

    pub(crate) const fn ends(self) -> [NodeId; 2] {
        match self {
            Self::Data(DataWire { output, input }) => [output.node_id, input.node_id],
            Self::Event(subscription) => [subscription.event.node_id, subscription.trigger.node_id],
        }
    }

    /// This wire where `remap` moves the ports of `node_id`: a trigger, which it does not name,
    /// stays. `None` where a port of its own has no match.
    pub(crate) fn remapped(self, node_id: NodeId, remap: &NodeRemap) -> Option<Self> {
        let moved = |map: &PortMap, held: NodeId, port: PortId| {
            if held == node_id {
                map.get(port)
            } else {
                Some(port)
            }
        };
        Some(match self {
            Self::Data(DataWire { output, input }) => Self::Data(DataWire {
                output: OutputPort {
                    port: moved(&remap.outputs, output.node_id, output.port)?,
                    ..output
                },
                input: InputPort {
                    port: moved(&remap.inputs, input.node_id, input.port)?,
                    ..input
                },
            }),
            Self::Event(Subscription { event, trigger }) => Self::Event(Subscription {
                event: EventPort {
                    event: moved(&remap.events, event.node_id, event.event)?,
                    ..event
                },
                trigger,
            }),
        })
    }

    /// Whether `graph` holds this wire, live or as a ghost. A wire is the same wire as a ghost,
    /// so its route outlives a load that cannot hold it.
    pub(crate) fn is_held_by(self, graph: &CoreGraph) -> bool {
        match self {
            Self::Data(DataWire { output, input }) => match graph.input_state_wire(input) {
                Some(source) => source == output,
                None => false,
            },
            Self::Event(subscription) => {
                graph.subscription_state(subscription) != SubscriptionState::Absent
            }
        }
    }
}
