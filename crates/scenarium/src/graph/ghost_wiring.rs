//! [`GhostWiring`]: the bindings and subscriptions a graph keeps and cannot hold.
//!
//! # Decisions
//!
//! - **Ghost wiring is the graph's, in tables of its own beside the live ones.** No reader of
//!   the [`Wiring`](crate::Wiring) sees a ghost, as none of the nodes sees a ghost node. As
//!   Blender keeps an undefined node's links in the tree
//!   ([undefined node](https://projects.blender.org/blender/blender/pulls/114783)) and Node-RED's
//!   unknown node "preserves the original configuration and connections"
//!   ([Unknown node](https://flowfuse.com/node-red/core-nodes/unknown/)). Refused: one table
//!   with a live-or-ghost mark on each binding, where one reader that forgets the mark compiles
//!   a ghost.
//! - **An input holds one binding, live or ghost**, and a subscription is made or kept, never
//!   both: the tables share no key ([`InputState`], [`SubscriptionState`]). An edit that binds
//!   an input replaces its ghost, as a wire dropped on a wired input replaces the wire. Refused:
//!   both on one input, where the load that could restore the ghost finds the input taken.
//! - **A ghost port's name and type ride on its ghost**, for an end no declaration the graph can
//!   read gives: a port its node declares reads the declaration, a ghost node's port its saved
//!   one. An edit that brings a port back leaves its saved name on the ghost, which the
//!   declaration outranks and the next load clears; no edit rewrites ghosts it does not touch.
//!   They go when the ghost goes, and an undo brings both back as one value. Refused: a table of
//!   lost ports for each node, which each removal has to prune and each undo refill.

use std::collections::BTreeMap;

use ::serde::{Deserialize, Serialize};

use crate::data::const_value::ConstValue;
use crate::decl::saved_decl::{SavedEvent, SavedPort};
use crate::graph::binding::Binding;
use crate::graph::subscription::Subscription;
use crate::graph::wiring;
use crate::identity::{EventPort, InputPort, NodeId, OutputPort, PortId};

/// A binding a graph keeps and cannot hold, with the ports as they were where a node no longer
/// declares them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GhostBinding {
    /// The input as it was, when no declaration the graph can read gives it.
    pub input: Option<SavedPort>,
    pub source: GhostSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GhostSource {
    Const(ConstValue),
    Wire {
        output: OutputPort,
        /// The output as it was, when no declaration the graph can read gives it.
        saved: Option<SavedPort>,
    },
}

impl GhostBinding {
    pub fn binding(&self) -> Binding {
        match &self.source {
            GhostSource::Const(value) => Binding::Const(value.clone()),
            GhostSource::Wire { output, .. } => Binding::Wire(*output),
        }
    }

    pub const fn output(&self) -> Option<OutputPort> {
        match &self.source {
            GhostSource::Const(_) => None,
            GhostSource::Wire { output, .. } => Some(*output),
        }
    }

    /// The port a ghost wire saved of its output's end.
    pub const fn saved_output(&self) -> Option<&SavedPort> {
        match &self.source {
            GhostSource::Const(_) => None,
            GhostSource::Wire { saved, .. } => saved.as_ref(),
        }
    }

    /// Whether `touches` holds of the node of `port`, the input it is kept on, or of its producer.
    pub fn touches(&self, port: InputPort, touches: impl Fn(NodeId) -> bool) -> bool {
        touches(port.node_id) || self.output().is_some_and(|output| touches(output.node_id))
    }
}

impl From<Binding> for GhostBinding {
    fn from(binding: Binding) -> Self {
        Self {
            input: None,
            source: match binding {
                Binding::Const(value) => GhostSource::Const(value),
                Binding::Wire(output) => GhostSource::Wire {
                    output,
                    saved: None,
                },
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GhostSubscription {
    /// The event as it was, when no declaration the graph can read gives it.
    pub event: Option<SavedEvent>,
    /// The trigger as it was, likewise; an `Outputs` node's is named as the interface event it
    /// passed out.
    pub trigger: Option<SavedEvent>,
}

/// What one input holds, so no edit leaves a live binding and a ghost on one input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputState {
    Unbound,
    Live(Binding),
    Ghost(GhostBinding),
}

impl InputState {
    /// The output it reads, by a wire or a ghost of one.
    pub const fn output(&self) -> Option<OutputPort> {
        match self {
            Self::Live(Binding::Wire(output)) => Some(*output),
            Self::Ghost(ghost) => ghost.output(),
            Self::Live(Binding::Const(_)) | Self::Unbound => None,
        }
    }
}

impl From<Option<Binding>> for InputState {
    fn from(binding: Option<Binding>) -> Self {
        binding.map_or(Self::Unbound, Self::Live)
    }
}

/// Whether a subscription is made, kept as a ghost, or neither; [`InputState`] for events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubscriptionState {
    Absent,
    Live,
    Ghost(GhostSubscription),
}

/// The bindings and subscriptions a graph keeps and cannot hold, shaped like its live tables.
/// Also what a removal takes out with a node: each ghost that touches it.
///
/// A graph's is read through [`Graph::ghost_wiring`](crate::Graph::ghost_wiring) and written
/// through the graph's own methods, which keep it apart from the live tables.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GhostWiring {
    #[serde(
        serialize_with = "crate::graph::serde::serialize_pairs",
        deserialize_with = "crate::graph::serde::deserialize_ghost_bindings"
    )]
    pub(super) bindings: BTreeMap<InputPort, GhostBinding>,
    #[serde(
        serialize_with = "crate::graph::serde::serialize_pairs",
        deserialize_with = "crate::graph::serde::deserialize_ghost_subscriptions"
    )]
    pub(super) subscriptions: BTreeMap<Subscription, GhostSubscription>,
}

impl GhostWiring {
    pub const fn is_empty(&self) -> bool {
        self.bindings.is_empty() && self.subscriptions.is_empty()
    }

    pub fn binding(&self, port: InputPort) -> Option<&GhostBinding> {
        self.bindings.get(&port)
    }

    pub fn bindings(&self) -> impl ExactSizeIterator<Item = (InputPort, &GhostBinding)> {
        self.bindings.iter().map(|(port, ghost)| (*port, ghost))
    }

    /// The ghosts on `node_id`'s own inputs, in port-id order: one contiguous range.
    pub fn bindings_on(&self, node_id: NodeId) -> impl Iterator<Item = (InputPort, &GhostBinding)> {
        self.bindings
            .range(InputPort::new(node_id, PortId::MIN)..)
            .take_while(move |(port, _)| port.node_id == node_id)
            .map(|(port, ghost)| (*port, ghost))
    }

    /// The ghost subscriptions to `emitter`'s events, by event, then subscriber: one contiguous
    /// range.
    pub fn subscriptions_from(
        &self,
        emitter: NodeId,
    ) -> impl Iterator<Item = (Subscription, &GhostSubscription)> {
        self.subscriptions
            .range(Subscription::new(EventPort::new(emitter, PortId::MIN), NodeId::nil())..)
            .take_while(move |(subscription, _)| subscription.event.node_id == emitter)
            .map(|(subscription, ghost)| (*subscription, ghost))
    }

    pub fn count_touching(&self, node_id: NodeId) -> usize {
        let touches = |id: NodeId| id == node_id;
        self.bindings
            .iter()
            .filter(|(port, ghost)| ghost.touches(**port, touches))
            .count()
            + self
                .subscriptions
                .keys()
                .filter(|subscription| subscription.touches(touches))
                .count()
    }

    pub fn subscription(&self, subscription: Subscription) -> Option<&GhostSubscription> {
        self.subscriptions.get(&subscription)
    }

    pub fn subscriptions(
        &self,
    ) -> impl ExactSizeIterator<Item = (Subscription, &GhostSubscription)> {
        self.subscriptions
            .iter()
            .map(|(subscription, ghost)| (*subscription, ghost))
    }

    /// Every ghost wire as (consumer input ← producer output); a ghost constant is none.
    pub fn wires(&self) -> impl Iterator<Item = (InputPort, OutputPort)> + '_ {
        self.bindings
            .iter()
            .filter_map(|(port, ghost)| Some((*port, ghost.output()?)))
    }

    /// The ghost wires that read `producer`'s outputs, by input. A scan: the ghost tables are
    /// empty on a healthy document. Refused: a cache of a node's ghost ends per revision.
    pub fn wires_from(&self, producer: NodeId) -> impl Iterator<Item = (InputPort, &GhostBinding)> {
        self.bindings().filter(move |(_, ghost)| {
            ghost
                .output()
                .is_some_and(|output| output.node_id == producer)
        })
    }

    pub fn subscriptions_to(
        &self,
        subscriber: NodeId,
    ) -> impl Iterator<Item = (Subscription, &GhostSubscription)> {
        self.subscriptions()
            .filter(move |(subscription, _)| subscription.trigger.node_id == subscriber)
    }

    /// Keep `ghost` on `port`, in place of the one it held.
    pub fn bind(&mut self, port: InputPort, ghost: GhostBinding) {
        self.bindings.insert(port, ghost);
    }

    /// Keep `subscription` as `ghost` says, in place of what it was kept as.
    pub fn subscribe(&mut self, subscription: Subscription, ghost: GhostSubscription) {
        self.subscriptions.insert(subscription, ghost);
    }

    /// Each ghost that touches any of `nodes`, from either end. `nodes` is ascending, each once.
    #[must_use]
    pub(crate) fn touching(&self, nodes: &[NodeId]) -> Self {
        let touches = wiring::touches(nodes);
        Self {
            bindings: self
                .bindings
                .iter()
                .filter(|(port, ghost)| ghost.touches(**port, touches))
                .map(|(port, ghost)| (*port, ghost.clone()))
                .collect(),
            subscriptions: self
                .subscriptions
                .iter()
                .filter(|(subscription, _)| subscription.touches(touches))
                .map(|(subscription, ghost)| (*subscription, ghost.clone()))
                .collect(),
        }
    }

    pub(crate) fn remove_touching(&mut self, nodes: &[NodeId]) -> Self {
        let touches = wiring::touches(nodes);
        Self {
            bindings: self
                .bindings
                .extract_if(.., |port, ghost| ghost.touches(*port, touches))
                .collect(),
            subscriptions: self
                .subscriptions
                .extract_if(.., |subscription, _| subscription.touches(touches))
                .collect(),
        }
    }

    /// Adds `other`'s, whose keys this holds none of.
    pub(super) fn extend(&mut self, other: Self) {
        self.bindings.extend(other.bindings);
        self.subscriptions.extend(other.subscriptions);
    }
}
