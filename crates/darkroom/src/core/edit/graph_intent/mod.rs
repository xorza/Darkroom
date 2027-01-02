//! What a widget wants the graph to look like, and how that lands.
//!
//! A [`GraphIntent`] is forward-only ("set X to Y", no history) and is the vocabulary every
//! surface of the editor speaks. [`GraphIntent::into_patch`] reads the state an intent overwrites
//! and folds the two into a reversible [`GraphPatch`].
//!
//! Intents are named for what a user did, steps for what the document can take back, so one
//! command may take several intents (duplicating a selection), and two opposite intents make one
//! kind of patch (adding and removing a node). A `GraphIntent` edits the graph, a
//! [`DockOperation`](palantir::DockOperation) the layout around it.

pub(crate) mod click_mode;
pub(crate) mod drag_start;
pub(crate) mod incoming_wires;
mod node_name;
pub(crate) mod node_property;
pub(crate) mod route_insert;

use std::collections::BTreeSet;
use std::iter;
use std::rc::Rc;

use glam::Vec2;
use scenarium::{
    BindRejection, Binding, BindingRejection, Boundary, Func, GhostBinding, GhostSubscription,
    Graph as CoreGraph, GraphId, InputPort, InputState, Library, Node, NodeId, NodeRemap,
    Subscription, SubscriptionRejection, SubscriptionState, Wiring,
};

use crate::core::document::Document;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::item_id::ItemId;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::wire_key::WireKey;
use crate::core::edit::error::{EditRefusal, IntentError, MalformedIntent, Role};
use crate::core::edit::fragment::Fragment;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::core::edit::keeps_boundary::keeps_boundary;
use crate::core::edit::landing::Landing;
use crate::core::edit::step::graph_draft::GraphDraft;
use crate::core::edit::step::graph_patch::GraphPatch;
use crate::core::edit::step::undo_step::UndoStep;
use crate::core::edit::unwired;
use crate::core::edit::validate;
use crate::core::edit::validate::Insertion;

/// World-space offset of duplicated nodes, so copies don't land on their originals, and the step a
/// paste takes off a node that stands at its place.
pub(crate) const DUPLICATE_OFFSET: Vec2 = Vec2::new(32.0, 32.0);

/// What the caller wants to change in the document's graph. Forward-only, with no `from` fields:
/// the previous value is captured at commit time by [`Self::into_patch`].
///
/// Every variant edits the graph and travels the frame's queue as its `Graph` tier; a layout
/// mutation is a [`DockOperation`](palantir::DockOperation) in the `View` tier.
#[derive(Clone, Debug)]
pub(crate) enum GraphIntent {
    /// Add one node that links state the document already resolves: a func in the library, or a
    /// built-in special.
    AddNode {
        /// Where the node lands on the canvas, at the top of the paint stack.
        pos: Vec2,
        node_id: NodeId,
        node: Node,
        /// Initial input bindings seeded with the node, usually each input's func-declared
        /// default (`Binding::Const`), so one undo removes node and seeds together. They must be
        /// the new node's own inputs; wiring into an existing node is a [`Self::SetInput`], a
        /// subscription a [`Self::SetSubscription`].
        bindings: Wiring,
    },
    RemoveNode {
        node_id: NodeId,
    },
    /// Put `with` in place of the node or ghost node `node_id`, under its id, where it was, its
    /// wiring moved through `remap` ([`Graph::replaced`](scenarium::Graph::replaced)): what the
    /// map names stays live where `with` takes it, the rest is kept as ghosts. A wire the map moves
    /// keeps its route. A sink comes in disabled where the replaced node was, so a disabled Save
    /// replaced by another does not write on the next run; any other node comes in as `with` is,
    /// as the editor has no switch to enable it by.
    ReplaceNode {
        node_id: NodeId,
        with: Node,
        remap: NodeRemap,
    },
    /// One frame of a drag of one or more node bodies and ties, in canvas-world coordinates:
    /// every member of `members` moves to its start plus `offset`.
    MoveSelection {
        /// Shared with the drag that latched them, so a frame copies no list.
        members: Rc<[DragStart]>,
        offset: Vec2,
    },
    RenameNode {
        node_id: NodeId,
        to: String,
    },
    SetInput {
        input: InputPort,
        to: Option<Binding>,
    },
    /// Put `to` on `input` as the graph can hold it: a live binding it does not admit is kept as a
    /// ghost, and a ghost stays one. What a copy of nodes lands with, as it may join wiring its
    /// new graph refuses.
    KeepInput {
        input: InputPort,
        to: InputState,
    },
    /// Replace the whole selection set; the undo layer captures the prior one.
    SetSelection {
        to: BTreeSet<ItemId>,
    },
    /// Lift a node, its body or a pinned output's preview widget, to the top of its graph's paint
    /// stack by setting its [`NodePlacement::z`] past every other. Stored view state, so it
    /// persists across save/load and walks with undo/redo.
    Raise {
        node_id: NodeId,
    },
    /// Set one scalar property of a node: its `disabled` flag or its cache mode.
    SetNodeProperty {
        node_id: NodeId,
        to: NodeProperty,
    },
    /// Add (`to = true`) or remove (`false`) an event subscription. Idempotent: a no-op when the
    /// subscription already matches.
    SetSubscription {
        subscription: Subscription,
        to: bool,
    },
    /// [`Self::KeepInput`] for a subscription. One no node of its subscriber's kind could ever
    /// hold makes nothing.
    KeepSubscription {
        subscription: Subscription,
        to: SubscriptionState,
    },
    /// Gather `wires` into a new tie at `pos`, which turns itself: what a tie line across wires
    /// leaves.
    TieWires {
        tie: TieId,
        pos: Vec2,
        wires: Vec<RouteInsert>,
    },
    /// Add `wires` to `tie`: a tie line that also crossed the tie.
    JoinTie {
        tie: TieId,
        wires: Vec<RouteInsert>,
    },
    /// Remove a tie: every wire through it leaves it.
    RemoveTie {
        tie: TieId,
    },
    /// Turn a tie's band.
    SetTieAngle {
        tie: TieId,
        angle: TieAngle,
    },
    /// Take one wire out of a tie; a tie left with no wire goes with it.
    ReleaseWire {
        tie: TieId,
        wire: WireKey,
    },
}

impl GraphIntent {
    /// The intents a click on `item` produces: the selection change, plus, for a node, a raise to
    /// the front. The raise is skipped when a toggling click removes `item` from the selection.
    /// Takes the committed selection, not a UI context, to keep the click policy beside the
    /// intents it builds.
    pub(crate) fn click(
        mode: ClickMode,
        selected: &BTreeSet<ItemId>,
        item: ItemId,
    ) -> impl Iterator<Item = Self> {
        let deselecting = mode == ClickMode::Toggle && selected.contains(&item);
        let raise = item.node().filter(|_| !deselecting);
        iter::once(Self::select_click(mode, selected, item))
            .chain(raise.map(|node_id| Self::Raise { node_id }))
    }

    /// The [`Self::SetSelection`] a click on `item` produces: a replacing click selects only it,
    /// a toggling one flips its membership.
    fn select_click(mode: ClickMode, selected: &BTreeSet<ItemId>, item: ItemId) -> Self {
        let mut to = match mode {
            ClickMode::Replace => BTreeSet::new(),
            ClickMode::Toggle => selected.clone(),
        };
        if mode == ClickMode::Toggle && selected.contains(&item) {
            to.remove(&item);
        } else {
            to.insert(item);
        }
        Self::SetSelection { to }
    }

    /// Drop the whole selection.
    pub(crate) const fn clear_selection() -> Self {
        Self::SetSelection {
            to: BTreeSet::new(),
        }
    }

    /// [`Self::SetInput`] taking a bare binding or `None`, which clears it.
    pub(crate) fn set_input(input: InputPort, to: impl Into<Option<Binding>>) -> Self {
        Self::SetInput {
            input,
            to: to.into(),
        }
    }

    /// What Select Ghosts selects in `graph`: each ghost node, and each node a ghost touches.
    pub(crate) fn select_ghosts(graph: &CoreGraph) -> Self {
        let wiring = graph.ghost_wiring();
        let mut to: BTreeSet<ItemId> = graph
            .ghost_nodes()
            .map(|(node_id, _)| ItemId::Node(node_id))
            .collect();
        for (input, ghost) in wiring.bindings() {
            to.insert(ItemId::Node(input.node_id));
            if let Some(output) = ghost.output() {
                to.insert(ItemId::Node(output.node_id));
            }
        }
        for (subscription, _) in wiring.subscriptions() {
            to.insert(ItemId::Node(subscription.event.node_id));
            to.insert(ItemId::Node(subscription.trigger.node_id));
        }
        Self::SetSelection { to }
    }

    /// What Remove Ghosts does to `graph`, committed as one undo entry: each ghost node goes with
    /// the ghosts that touch it, and each other ghost binding and subscription is cleared.
    pub(crate) fn remove_ghosts(graph: &CoreGraph) -> Vec<Self> {
        let ghost_node = |node_id: NodeId| graph.ghost_node(node_id).is_some();
        let wiring = graph.ghost_wiring();
        let nodes = graph
            .ghost_nodes()
            .map(|(node_id, _)| Self::RemoveNode { node_id });
        let bindings = wiring
            .bindings()
            .filter(|(input, ghost)| {
                !ghost_node(input.node_id)
                    && !ghost
                        .output()
                        .is_some_and(|output| ghost_node(output.node_id))
            })
            .map(|(input, _)| Self::set_input(input, None));
        let subscriptions = wiring
            .subscriptions()
            .filter(|(subscription, _)| {
                !ghost_node(subscription.event.node_id) && !ghost_node(subscription.trigger.node_id)
            })
            .map(|(subscription, _)| Self::SetSubscription {
                subscription,
                to: false,
            });
        nodes.chain(bindings).chain(subscriptions).collect()
    }

    /// Clone the selection of `graph` of `document`: each node gets a fresh id and an offset
    /// position, const-value bindings copy verbatim, the wires and ties among the selected nodes
    /// are recreated against the clones, and the copies end up selected. A wire whose source is
    /// outside the selection goes as `incoming` says ([`Fragment::capture`]). Ids come from
    /// `fresh`, random in the editor and a counter in a test. Empty when no node is selected; a
    /// selected ghost node is skipped.
    ///
    /// A list, not an intent of its own: duplicating is an editor command built from the
    /// vocabulary, queued in one frame so it commits as one undo entry.
    pub(crate) fn duplicate(
        document: &Document,
        graph: GraphId,
        library: &Library,
        incoming: IncomingWires,
        fresh: impl FnMut() -> u128,
    ) -> Vec<Self> {
        let selected = &document.view(graph).selected;
        Fragment::capture(document, graph, library, selected, incoming)
            .remap(fresh)
            .fragment
            .into_intents(DUPLICATE_OFFSET)
    }

    /// What Delete does to a selection, and Cut to what its clip took: one removal per member,
    /// every node before every tie, committed as one undo entry. A tie a node's removal took with
    /// it is stale by its turn and gives no step.
    pub(crate) fn remove(items: &BTreeSet<ItemId>) -> impl Iterator<Item = Self> + '_ {
        items.iter().map(|&item| match item {
            ItemId::Node(node_id) => Self::RemoveNode { node_id },
            ItemId::Tie(tie) => Self::RemoveTie { tie },
        })
    }

    /// Read the state this intent overwrites out of `graph` of `document` and fold the two into a
    /// [`GraphPatch`]. Pure: does not write to the document.
    ///
    /// The only gate between a caller and the document: an `Ok` result proves replaying the patch
    /// trips no assert and leaves the document passing [`Document::validate`], with a graph every
    /// compile accepts. Widgets only violate the staleness half; anything else is a bug.
    ///
    /// An empty patch is what a gesture spanning frames gives normally: the anchor node vanished,
    /// or a port, a wire or a compound it named did, or the edit is refused by design (a
    /// cycle-forming bind). A [`MalformedIntent`] means the payload could never have applied.
    /// ([`Self::MoveSelection`] and [`Self::SetSelection`] instead drop vanished members
    /// individually.)
    fn into_patch(
        self,
        document: &Document,
        graph_id: GraphId,
        library: &Library,
    ) -> Result<GraphPatch, IntentError> {
        let (graph, view) = (document.graphs.graph(graph_id), document.view(graph_id));
        let scope = document.graphs.scope(library, graph_id);
        let mut draft = GraphDraft::new(document, graph_id);
        match self {
            Self::AddNode {
                pos,
                node_id,
                node,
                bindings,
            } => {
                validate::fresh_node_id(graph, node_id)?;
                let pos = validate::reachable_pos(pos, Role::AddNode)?;
                let Some(decl) = validate::resolving_node(scope, &node)? else {
                    return Ok(GraphPatch::default());
                };
                // A second `Outputs` node, which would give an interface output two producers.
                if node.boundary() == Some(Boundary::Outputs)
                    && graph
                        .iter()
                        .any(|held| held.boundary() == Some(Boundary::Outputs))
                {
                    return Err(EditRefusal::BoundaryNode.into());
                }
                // An instance that places a compound inside itself, or one that takes a graph past
                // a bound.
                document
                    .graphs
                    .admit_nodes(graph_id, [&node])
                    .map_err(EditRefusal::Placement)?;
                validate::seed_bindings(
                    graph,
                    scope,
                    Insertion {
                        node_id,
                        decl,
                        bindings: &bindings,
                    },
                )?;
                // Fixed here, not at write time, so a redo restores the original depth.
                let placement = NodePlacement {
                    pos,
                    z: view.front_z(),
                };
                let mut node = node;
                node.name = node
                    .name
                    .map(|wanted| node_name::free(graph, scope, &wanted));
                draft.add_node(node_id, node, placement);
                for (port, binding) in bindings.bindings() {
                    draft.set_input(port, InputState::Live(binding.clone()));
                }
            }
            Self::RemoveNode { node_id } => {
                validate::non_nil_node(node_id, Role::RemoveNode)?;
                if keeps_boundary(graph, node_id) {
                    return Err(EditRefusal::BoundaryNode.into());
                }
                if !graph.holds(node_id) {
                    return Ok(GraphPatch::default());
                }
                for input in draft.remove_node(node_id) {
                    let default = unwired::binding(graph, scope, input);
                    draft.set_input(input, InputState::from(default));
                }
            }
            Self::ReplaceNode {
                node_id,
                with,
                remap,
            } => {
                validate::non_nil_node(node_id, Role::RemoveNode)?;
                if !graph.holds(node_id) {
                    return Ok(GraphPatch::default());
                }
                let Some(decl) = validate::resolving_node(scope, &with)? else {
                    return Ok(GraphPatch::default());
                };
                let held = graph.find(node_id).and_then(Node::boundary);
                if with.boundary().is_some() || held.is_some() {
                    return Err(EditRefusal::BoundaryNode.into());
                }
                document
                    .graphs
                    .admit_replacement(graph_id, node_id, &with)
                    .map_err(EditRefusal::Placement)?;
                let mut with = with;
                if decl.func().is_some_and(Func::sink) {
                    let ghost = || graph.ghost_node(node_id).map(|ghost| &ghost.node);
                    let replaced = graph.find(node_id).or_else(ghost);
                    with.disabled = replaced.is_some_and(|node| node.disabled);
                }
                let record = graph.replaced(scope, node_id, with, &remap);
                draft.replace_node(&record, |wire| wire.remapped(node_id, &remap));
            }
            Self::MoveSelection { members, offset } => {
                draft.reserve_places(members.len());
                for member in members.iter() {
                    let to = validate::reachable_pos(member.pos + offset, Role::MoveSelection)?;
                    draft.set_pos(member.item, to);
                }
            }
            Self::RenameNode { node_id, to } => {
                let Some(node) = validate::live_node(graph, node_id, Role::RenameNode)? else {
                    return Ok(GraphPatch::default());
                };
                // A blank name, or the title an unnamed node already reads, leaves it reading its
                // declaration's.
                let to = to.trim();
                let to = (!to.is_empty() && (node.name.is_some() || to != scope.title(node)))
                    .then(|| to.to_owned());
                if let Some(node) = draft.node_mut(node_id) {
                    node.name = to;
                }
            }
            Self::SetInput { input, to } => {
                let destination =
                    validate::live_node(graph, input.node_id, Role::SetInputDestination)?;
                let from = graph.input_state(input);
                let to = if let Some(binding) = to {
                    if destination.is_none() {
                        return Ok(GraphPatch::default());
                    }
                    // A wire held across frames can outlive its producer.
                    if let Binding::Wire(source) = &binding
                        && validate::live_node(graph, source.node_id, Role::SetInputProducer)?
                            .is_none()
                    {
                        return Ok(GraphPatch::default());
                    }
                    match graph.admit_bind(scope, input, &binding) {
                        Ok(()) => {}
                        // A compile refuses a cyclic graph. The canvas snap filter normally stops
                        // it earlier; this guards every binding path.
                        Err(BindRejection::Cycle) => return Ok(GraphPatch::default()),
                        // A port held across frames can outlive its declaration, as an undo or a
                        // library update takes it.
                        Err(BindRejection::Binding(
                            BindingRejection::UndeclaredInput | BindingRejection::UndeclaredOutput,
                        )) => return Ok(GraphPatch::default()),
                        Err(BindRejection::Binding(rejection)) => {
                            return Err(MalformedIntent::Rejected {
                                port: input,
                                rejection,
                            }
                            .into());
                        }
                        Err(BindRejection::GhostNode { .. }) => {
                            unreachable!("both ends are nodes, as read above")
                        }
                    }
                    InputState::Live(binding)
                } else {
                    // Clearing removes what the input holds, a ghost on a ghost node's input
                    // included. An input that loses a wire, live or ghost, holds the default its
                    // node declares, as `unwired::binding` gives.
                    let default = from
                        .output()
                        .and_then(|_| unwired::binding(graph, scope, input));
                    InputState::from(default)
                };
                draft.set_input(input, to);
            }
            Self::KeepInput { input, to } => {
                validate::non_nil_node(input.node_id, Role::KeepInputDestination)?;
                let producer = to.output().map(|output| output.node_id);
                if let Some(producer) = producer {
                    validate::non_nil_node(producer, Role::KeepInputProducer)?;
                }
                if !graph.holds(input.node_id) || producer.is_some_and(|id| !graph.holds(id)) {
                    return Ok(GraphPatch::default());
                }
                let to = match to {
                    InputState::Live(binding)
                        if graph.admit_bind(scope, input, &binding).is_err() =>
                    {
                        InputState::Ghost(GhostBinding::from(binding))
                    }
                    to => to,
                };
                draft.set_input(input, to);
            }
            Self::SetSelection { to } => {
                // The rubber band snapshots identities at drag start, so an undo can remove one
                // before release.
                let to: BTreeSet<ItemId> =
                    to.into_iter().filter(|&item| view.holds(item)).collect();
                draft.select_only(&to);
            }
            Self::Raise { node_id } => {
                validate::non_nil_node(node_id, Role::Raise)?;
                if let (Some(placement), Some(to)) =
                    (draft.placement_mut(node_id), view.raised_z(node_id))
                {
                    placement.z = to;
                }
            }
            Self::SetNodeProperty { node_id, to } => {
                validate::non_nil_node(node_id, Role::SetNodeProperty)?;
                let Some(node) = draft.node_mut(node_id) else {
                    return Ok(GraphPatch::default());
                };
                match to {
                    NodeProperty::Disabled(to) => node.disabled = to,
                    NodeProperty::RuntimeCache(to) => {
                        *node
                            .cache_mut()
                            .ok_or(MalformedIntent::NoCacheMode { node_id })? = to;
                    }
                    NodeProperty::Compound(to) => {
                        let refused = MalformedIntent::NotRepointable { node_id };
                        let from = node.compound().ok_or(refused)?;
                        let graphs = &document.graphs;
                        let (Some(held), Some(target)) =
                            (graphs.compound(from), graphs.compound(to))
                        else {
                            return Ok(GraphPatch::default());
                        };
                        if held.decl.interface != target.decl.interface {
                            return Err(refused.into());
                        }
                        node.set_compound(to);
                        graphs
                            .admit_replacement(graph_id, node_id, node)
                            .map_err(EditRefusal::Placement)?;
                    }
                }
            }
            Self::SetSubscription {
                subscription,
                to: subscribe,
            } => {
                let Subscription { event, trigger } = subscription;
                let subscriber = trigger.node_id;
                validate::non_nil_node(event.node_id, Role::SetSubscriptionEmitter)?;
                validate::non_nil_node(subscriber, Role::SetSubscriptionSubscriber)?;
                // An unsubscribe of a vanished node leaves it absent, as it is.
                if subscribe {
                    if graph.find(event.node_id).is_none() || graph.find(subscriber).is_none() {
                        return Ok(GraphPatch::default());
                    }
                    match graph.admit_subscription(scope, subscription) {
                        Ok(()) => {}
                        // As an undeclared port of a wire.
                        Err(
                            SubscriptionRejection::UndeclaredEvent
                            | SubscriptionRejection::UndeclaredTrigger,
                        ) => return Ok(GraphPatch::default()),
                        Err(
                            rejection @ (SubscriptionRejection::SelfSubscription
                            | SubscriptionRejection::ImpossibleTrigger),
                        ) => {
                            return Err(MalformedIntent::RejectedSubscription {
                                subscription,
                                rejection,
                            }
                            .into());
                        }
                    }
                }
                let to = if subscribe {
                    SubscriptionState::Live
                } else {
                    SubscriptionState::Absent
                };
                draft.set_subscription(subscription, to);
            }
            Self::KeepSubscription { subscription, to } => {
                let Subscription { event, trigger } = subscription;
                validate::non_nil_node(event.node_id, Role::KeepSubscriptionEmitter)?;
                validate::non_nil_node(trigger.node_id, Role::KeepSubscriptionSubscriber)?;
                let ends = [event.node_id, trigger.node_id];
                if !ends.into_iter().all(|node_id| graph.holds(node_id))
                    || graph.impossible(subscription).is_some()
                {
                    return Ok(GraphPatch::default());
                }
                let admitted = || {
                    ends.into_iter()
                        .all(|node_id| graph.find(node_id).is_some())
                        && graph.admit_subscription(scope, subscription).is_ok()
                };
                let to = match to {
                    SubscriptionState::Live if !admitted() => {
                        SubscriptionState::Ghost(GhostSubscription::default())
                    }
                    to => to,
                };
                draft.set_subscription(subscription, to);
            }
            Self::TieWires { tie, pos, wires } => {
                validate::non_nil_tie(tie, Role::TieWires)?;
                let pos = validate::reachable_pos(pos, Role::TieWires)?;
                if view.ties.contains_key(&tie) {
                    return Err(MalformedIntent::TieAlreadyExists { tie }.into());
                }
                if wires.is_empty() {
                    return Err(MalformedIntent::EmptyTie { tie }.into());
                }
                let angle = TieAngle::Auto;
                draft.add_tie(tie, Tie { pos, angle });
                if !insert_routes(graph, &mut draft, tie, &wires) {
                    return Ok(GraphPatch::default());
                }
            }
            // A tie gone since the gesture started is stale.
            Self::JoinTie { tie, wires } => {
                validate::non_nil_tie(tie, Role::JoinTie)?;
                if !view.ties.contains_key(&tie) {
                    return Ok(GraphPatch::default());
                }
                insert_routes(graph, &mut draft, tie, &wires);
            }
            Self::RemoveTie { tie } => {
                validate::non_nil_tie(tie, Role::RemoveTie)?;
                if !view.ties.contains_key(&tie) {
                    return Ok(GraphPatch::default());
                }
                draft.remove_tie(tie);
            }
            Self::SetTieAngle { tie, angle } => {
                validate::non_nil_tie(tie, Role::SetTieAngle)?;
                if let TieAngle::Pinned(degrees) = angle
                    && !angle.is_valid()
                {
                    return Err(MalformedIntent::InvalidTieAngle { tie, degrees }.into());
                }
                if let Some(tie) = draft.tie_mut(tie) {
                    tie.angle = angle;
                }
            }
            // A menu stays open across frames, so the wire may have left the tie since.
            Self::ReleaseWire { tie, wire } => {
                validate::non_nil_tie(tie, Role::ReleaseWire)?;
                if !view
                    .routes
                    .get(&wire)
                    .is_some_and(|route| route.contains(tie))
                {
                    return Ok(GraphPatch::default());
                }
                draft.leave(wire, tie);
            }
        }
        Ok(draft.finish())
    }

    /// Whether the intent writes the graph itself, not the view of it; a read-only compound
    /// refuses it.
    const fn writes_graph(&self) -> bool {
        match self {
            Self::AddNode { .. }
            | Self::RemoveNode { .. }
            | Self::ReplaceNode { .. }
            | Self::RenameNode { .. }
            | Self::SetInput { .. }
            | Self::KeepInput { .. }
            | Self::SetNodeProperty { .. }
            | Self::SetSubscription { .. }
            | Self::KeepSubscription { .. } => true,
            Self::MoveSelection { .. }
            | Self::SetSelection { .. }
            | Self::Raise { .. }
            | Self::TieWires { .. }
            | Self::JoinTie { .. }
            | Self::RemoveTie { .. }
            | Self::SetTieAngle { .. }
            | Self::ReleaseWire { .. } => false,
        }
    }

    /// Build, no-op-filter, and apply one intent against `graph` of `document`: the entry every
    /// frontend drives its per-intent loop through.
    ///
    /// The one [`UndoStep`] it makes goes into `landing`, or none when nothing came of the intent.
    /// Only a payload that could never have applied is an `Err` (see [`Self::into_patch`]).
    /// [`UndoStep::apply`] stays separate for redo, which replays already-valid history.
    pub(crate) fn commit(
        self,
        document: &mut Document,
        graph: GraphId,
        library: &Library,
        landing: &mut Landing,
    ) -> Result<(), IntentError> {
        if self.writes_graph()
            && let Some(why) = document.read_only(graph)
        {
            return Err(EditRefusal::ReadOnly { why }.into());
        }
        let patch = self.into_patch(document, graph, library)?;
        landing.land(document, UndoStep::Graph { graph, patch });
        Ok(())
    }
}

/// Put `tie` on each of `wires`' routes, at its crossed piece or past the route's last tie, and
/// return whether it went on any. A wire the graph lost since the line crossed it is passed over,
/// and so is one already through `tie`.
fn insert_routes(
    graph: &CoreGraph,
    draft: &mut GraphDraft<'_>,
    tie: TieId,
    wires: &[RouteInsert],
) -> bool {
    let mut inserted = false;
    for &RouteInsert { wire, at } in wires {
        if !wire.is_held_by(graph) {
            continue;
        }
        let mut steps: Vec<TieId> = draft
            .held_route(wire)
            .map_or_default(|route| route.iter().copied().collect());
        if steps.contains(&tie) {
            continue;
        }
        steps.insert(at.min(steps.len()), tie);
        draft.set_route(wire, Route::new(steps));
        inserted = true;
    }
    inserted
}

#[cfg(test)]
pub(crate) mod test_internals {
    use glam::Vec2;
    use scenarium::{GraphId, Library, Node, NodeId, Wiring};

    use crate::core::document::Document;
    use crate::core::edit::error::IntentError;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::landing::Landing;
    use crate::core::edit::step::undo_step::UndoStep;

    impl GraphIntent {
        /// [`Self::commit`] on the main graph of an intent that commits at most one step.
        pub(crate) fn commit_one(
            self,
            document: &mut Document,
            library: &Library,
        ) -> Result<Option<UndoStep>, IntentError> {
            let mut landing = Landing::default();
            self.commit(document, GraphId::Main, library, &mut landing)?;
            let mut steps = landing.steps;
            assert!(steps.len() <= 1, "the intent committed {steps:?}");
            Ok(steps.pop())
        }

        /// An `AddNode` of `node` at `pos` under `node_id`, seeding no binding.
        pub(crate) fn add_node(pos: Vec2, node_id: NodeId, node: Node) -> Self {
            Self::AddNode {
                pos,
                node_id,
                node,
                bindings: Wiring::default(),
            }
        }
    }
}

#[cfg(test)]
mod tests;
