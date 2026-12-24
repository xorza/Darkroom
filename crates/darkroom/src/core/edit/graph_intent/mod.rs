//! What a widget wants the graph to look like, and how that lands.
//!
//! A [`GraphIntent`] is forward-only ("set X to Y", no history) and is the vocabulary every
//! surface of the editor speaks. [`GraphIntent::into_step`] reads the state an intent overwrites
//! and folds the two into a reversible [`UndoStep`].
//!
//! Intents are named for what a user did, steps for what the document can take back, so one
//! intent may lower to several steps (duplicating a selection) and two opposite intents to one
//! step (adding and removing a node). A `GraphIntent` edits the graph, a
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
    BindRejection, Binding, BindingRejection, Boundary, DetachedNode, DetachedNodeParts,
    GhostBinding, GhostSubscription, GhostWiring, Graph as CoreGraph, GraphId, InputPort,
    InputState, Library, Node, NodeId, NodeRemap, Subscription, SubscriptionRejection,
    SubscriptionState, Wiring,
};

use crate::core::document::Document;
use crate::core::document::graph_view::{GraphView, NodePlacement};
use crate::core::document::item_id::ItemId;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::viewport::Viewport;
use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::error::{EditRefusal, IntentError, MalformedIntent, Role};
use crate::core::edit::fragment::Fragment;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::graph_intent::node_property::NodeProperty;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::core::edit::step::change::Change;
use crate::core::edit::step::graph_step::GraphStep;
use crate::core::edit::step::set_depth::SetDepth;
use crate::core::edit::step::set_input::SetInput;
use crate::core::edit::step::set_node::{NodeEntry, SetNode};
use crate::core::edit::step::set_node_name::SetNodeName;
use crate::core::edit::step::set_node_property::{PropertyChange, SetNodeProperty};
use crate::core::edit::step::set_poss::{Move, SetPoss};
use crate::core::edit::step::set_selection::SetSelection;
use crate::core::edit::step::set_subscription::SetSubscription;
use crate::core::edit::step::set_ties::TiesDraft;
use crate::core::edit::step::undo_step::UndoStep;
use crate::core::edit::unwired;
use crate::core::edit::validate;
use crate::core::edit::validate::Insertion;

/// World-space offset of duplicated nodes, so copies don't land on their originals.
const DUPLICATE_OFFSET: Vec2 = Vec2::new(32.0, 32.0);

/// What the caller wants to change in the document's graph. Forward-only, with no `from` fields:
/// the previous value is captured at commit time by [`Self::into_step`].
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
    /// map names stays live where `with` takes it, the rest is kept as ghosts. One undo entry.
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
    /// Move the graph camera. Written straight into the document, it records no undo step:
    /// `crates/darkroom/AGENTS.md`, "Undo", "The camera is outside the undo history".
    SetViewport {
        to: Viewport,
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
    /// complete [`GraphStep`]. Pure: does not write to the document.
    ///
    /// The only gate between a caller and the document: an `Ok` result proves replaying the step
    /// trips no assert and leaves the document passing [`Document::validate`], with a graph every
    /// compile accepts. Widgets only violate the staleness half; anything else is a bug.
    ///
    /// `Ok(None)` is what a gesture spanning frames does normally: the anchor node vanished, or a
    /// port, a wire or a compound it named did, or the edit is refused by design (a cycle-forming
    /// bind). A [`MalformedIntent`] means the payload could never have applied.
    /// ([`Self::MoveSelection`] and [`Self::SetSelection`] instead drop vanished members
    /// individually.)
    fn into_step(
        self,
        document: &Document,
        graph_id: GraphId,
        library: &Library,
    ) -> Result<Option<GraphStep>, IntentError> {
        let (graph, view) = (document.graphs.graph(graph_id), document.view(graph_id));
        let scope = document.graphs.scope(library, graph_id);
        let step = match self {
            Self::AddNode {
                pos,
                node_id,
                node,
                bindings,
            } => {
                validate::fresh_node_id(graph, node_id)?;
                validate::finite_pos(pos, Role::AddNode)?;
                let Some(decl) = validate::resolving_node(scope, &node)? else {
                    return Ok(None);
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
                let detached = DetachedNode::new(DetachedNodeParts {
                    node_id,
                    node,
                    wiring: bindings,
                    ghost_wiring: GhostWiring::default(),
                })
                .map_err(MalformedIntent::from)?;
                GraphStep::Node(Box::new(SetNode::insertion(detached, placement)))
            }
            Self::RemoveNode { node_id } => {
                validate::non_nil_node(node_id, Role::RemoveNode)?;
                // A compound keeps its `Outputs` node and one `Inputs` node; a selection that holds
                // them deletes the rest.
                let kept = match graph.find(node_id).and_then(Node::boundary) {
                    Some(Boundary::Outputs) => true,
                    Some(Boundary::Inputs) => {
                        graph
                            .iter()
                            .filter(|node| node.boundary() == Some(Boundary::Inputs))
                            .count()
                            == 1
                    }
                    None => false,
                };
                if kept {
                    return Err(EditRefusal::BoundaryNode.into());
                }
                let Some(entry) = NodeEntry::capture(document, graph_id, node_id) else {
                    return Ok(None);
                };
                let mut ties = TiesDraft::new(view);
                ties.release(entry.wires());
                ties.release(entry.ghost_wires());
                GraphStep::Node(Box::new(SetNode::removal(entry, ties.finish())))
            }
            Self::MoveSelection { members, offset } => {
                let mut moves = Vec::with_capacity(members.len());
                for member in members.iter() {
                    let to = member.pos + offset;
                    validate::finite_pos(to, Role::MoveSelection)?;
                    let Some(from) = view.pos(member.item) else {
                        continue;
                    };
                    moves.push(Move {
                        item: member.item,
                        pos: Change { from, to },
                    });
                }
                GraphStep::Poss(SetPoss { moves })
            }
            Self::RenameNode { node_id, to } => {
                let Some(node) = validate::live_node(graph, node_id, Role::RenameNode)? else {
                    return Ok(None);
                };
                // A blank name, or the title an unnamed node already reads, leaves it reading its
                // declaration's.
                let to = to.trim();
                let to = (!to.is_empty() && (node.name.is_some() || to != scope.title(node)))
                    .then(|| to.to_owned());
                GraphStep::NodeName(SetNodeName {
                    node_id,
                    name: Change {
                        from: node.name.clone(),
                        to,
                    },
                })
            }
            Self::SetInput { input, to } => {
                let destination =
                    validate::live_node(graph, input.node_id, Role::SetInputDestination)?;
                let from = graph.input_state(input);
                let to = if let Some(binding) = to {
                    if destination.is_none() {
                        return Ok(None);
                    }
                    // A wire held across frames can outlive its producer.
                    if let Binding::Wire(source) = &binding
                        && validate::live_node(graph, source.node_id, Role::SetInputProducer)?
                            .is_none()
                    {
                        return Ok(None);
                    }
                    match graph.admit_bind(scope, input, &binding) {
                        Ok(()) => {}
                        // A compile refuses a cyclic graph. The canvas snap filter normally stops
                        // it earlier; this guards every binding path.
                        Err(BindRejection::Cycle) => return Ok(None),
                        // A port held across frames can outlive its declaration, as an undo or a
                        // library update takes it.
                        Err(BindRejection::Binding(
                            BindingRejection::UndeclaredInput | BindingRejection::UndeclaredOutput,
                        )) => return Ok(None),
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
                if destination.is_none() && from == to {
                    return Ok(None);
                }
                input_step(view, input, Change { from, to })
            }
            Self::KeepInput { input, to } => {
                validate::non_nil_node(input.node_id, Role::KeepInputDestination)?;
                let producer = to.output().map(|output| output.node_id);
                if let Some(producer) = producer {
                    validate::non_nil_node(producer, Role::KeepInputProducer)?;
                }
                if !graph.holds(input.node_id) || producer.is_some_and(|id| !graph.holds(id)) {
                    return Ok(None);
                }
                let to = match to {
                    InputState::Live(binding)
                        if graph.admit_bind(scope, input, &binding).is_err() =>
                    {
                        InputState::Ghost(GhostBinding::from(binding))
                    }
                    to => to,
                };
                let from = graph.input_state(input);
                input_step(view, input, Change { from, to })
            }
            Self::SetSelection { to } => {
                // The rubber band snapshots identities at drag start, so an undo can remove one
                // before release.
                let to: BTreeSet<ItemId> =
                    to.into_iter().filter(|&item| view.holds(item)).collect();
                GraphStep::Selection(SetSelection {
                    toggled: view.selected.symmetric_difference(&to).copied().collect(),
                })
            }
            Self::Raise { node_id } => {
                validate::non_nil_node(node_id, Role::Raise)?;
                let (Some(placement), Some(to)) =
                    (view.node_placements.get(&node_id), view.raised_z(node_id))
                else {
                    return Ok(None);
                };
                GraphStep::Depth(SetDepth {
                    node_id,
                    z: Change {
                        from: placement.z,
                        to,
                    },
                })
            }
            Self::SetNodeProperty { node_id, to } => {
                let Some(node) = validate::live_node(graph, node_id, Role::SetNodeProperty)? else {
                    return Ok(None);
                };
                let property = match to {
                    NodeProperty::Disabled(to) => PropertyChange::Disabled(Change {
                        from: node.disabled,
                        to,
                    }),
                    NodeProperty::RuntimeCache(to) => PropertyChange::RuntimeCache(Change {
                        from: node
                            .cache()
                            .ok_or(MalformedIntent::NoCacheMode { node_id })?,
                        to,
                    }),
                    NodeProperty::Compound(to) => {
                        let refused = MalformedIntent::NotRepointable { node_id };
                        let from = node.compound().ok_or(refused)?;
                        let graphs = &document.graphs;
                        let (Some(held), Some(target)) =
                            (graphs.compound(from), graphs.compound(to))
                        else {
                            return Ok(None);
                        };
                        if held.decl.interface != target.decl.interface {
                            return Err(refused.into());
                        }
                        let mut placed = node.clone();
                        placed.set_compound(to);
                        graphs
                            .admit_replacement(graph_id, node_id, &placed)
                            .map_err(EditRefusal::Placement)?;
                        PropertyChange::Compound(Change { from, to })
                    }
                };
                GraphStep::NodeProperty(SetNodeProperty { node_id, property })
            }
            Self::SetViewport { .. } => {
                unreachable!("`commit` writes the camera, which no step records")
            }
            Self::ReplaceNode { .. } => {
                unreachable!("`commit` lands a replace as two steps")
            }
            Self::SetSubscription {
                subscription,
                to: subscribe,
            } => {
                let Subscription { event, trigger } = subscription;
                let subscriber = trigger.node_id;
                validate::non_nil_node(event.node_id, Role::SetSubscriptionEmitter)?;
                validate::non_nil_node(subscriber, Role::SetSubscriptionSubscriber)?;
                // An unsubscribe of a vanished node no-ops (from == to == false).
                if subscribe {
                    if graph.find(event.node_id).is_none() || graph.find(subscriber).is_none() {
                        return Ok(None);
                    }
                    match graph.admit_subscription(scope, subscription) {
                        Ok(()) => {}
                        // As an undeclared port of a wire.
                        Err(
                            SubscriptionRejection::UndeclaredEvent
                            | SubscriptionRejection::UndeclaredTrigger,
                        ) => return Ok(None),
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
                let from = graph.subscription_state(subscription);
                let to = if subscribe {
                    SubscriptionState::Live
                } else {
                    SubscriptionState::Absent
                };
                subscription_step(view, subscription, Change { from, to })
            }
            Self::KeepSubscription { subscription, to } => {
                let Subscription { event, trigger } = subscription;
                validate::non_nil_node(event.node_id, Role::KeepSubscriptionEmitter)?;
                validate::non_nil_node(trigger.node_id, Role::KeepSubscriptionSubscriber)?;
                let ends = [event.node_id, trigger.node_id];
                if !ends.into_iter().all(|node_id| graph.holds(node_id))
                    || graph.impossible(subscription).is_some()
                {
                    return Ok(None);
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
                let from = graph.subscription_state(subscription);
                subscription_step(view, subscription, Change { from, to })
            }
            Self::TieWires { tie, pos, wires } => {
                validate::non_nil_tie(tie, Role::TieWires)?;
                validate::finite_pos(pos, Role::TieWires)?;
                if view.ties.contains_key(&tie) {
                    return Err(MalformedIntent::TieAlreadyExists { tie }.into());
                }
                if wires.is_empty() {
                    return Err(MalformedIntent::EmptyTie { tie }.into());
                }
                let mut ties = TiesDraft::new(view);
                ties.set_tie(
                    tie,
                    Some(Tie {
                        pos,
                        angle: TieAngle::Auto,
                    }),
                );
                if !insert_routes(graph, &mut ties, tie, &wires) {
                    return Ok(None);
                }
                GraphStep::Ties(ties.finish())
            }
            // A tie gone since the gesture started is stale.
            Self::JoinTie { tie, wires } => {
                validate::non_nil_tie(tie, Role::JoinTie)?;
                if !view.ties.contains_key(&tie) {
                    return Ok(None);
                }
                let mut ties = TiesDraft::new(view);
                insert_routes(graph, &mut ties, tie, &wires);
                GraphStep::Ties(ties.finish())
            }
            Self::RemoveTie { tie } => {
                validate::non_nil_tie(tie, Role::RemoveTie)?;
                if !view.ties.contains_key(&tie) {
                    return Ok(None);
                }
                let mut ties = TiesDraft::new(view);
                ties.remove_tie(tie);
                GraphStep::Ties(ties.finish())
            }
            Self::SetTieAngle { tie, angle } => {
                validate::non_nil_tie(tie, Role::SetTieAngle)?;
                if let TieAngle::Pinned(degrees) = angle
                    && !angle.is_valid()
                {
                    return Err(MalformedIntent::InvalidTieAngle { tie, degrees }.into());
                }
                let Some(&placed) = view.ties.get(&tie) else {
                    return Ok(None);
                };
                let mut ties = TiesDraft::new(view);
                ties.set_tie(tie, Some(Tie { angle, ..placed }));
                GraphStep::Ties(ties.finish())
            }
            // A menu stays open across frames, so the wire may have left the tie since.
            Self::ReleaseWire { tie, wire } => {
                validate::non_nil_tie(tie, Role::ReleaseWire)?;
                if !view
                    .routes
                    .get(&wire)
                    .is_some_and(|route| route.contains(tie))
                {
                    return Ok(None);
                }
                let mut ties = TiesDraft::new(view);
                ties.leave(wire, tie);
                GraphStep::Ties(ties.finish())
            }
        };
        Ok(Some(step))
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
            | Self::SetViewport { .. }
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
    /// Pushes each committed [`UndoStep`] onto `steps` in order: none when nothing came of the
    /// intent. A node's removal is followed by a [`Self::SetInput`] for each input it fed that
    /// takes its default back ([`unwired::binding`]). Only a payload that could never have
    /// applied is an `Err` (see [`Self::into_step`]). [`UndoStep::apply`] stays separate for
    /// redo, which replays already-valid history.
    pub(crate) fn commit(
        self,
        document: &mut Document,
        graph: GraphId,
        library: &Library,
        steps: &mut Vec<UndoStep>,
    ) -> Result<(), IntentError> {
        if self.writes_graph()
            && let Some(why) = document.read_only(graph)
        {
            return Err(EditRefusal::ReadOnly { why }.into());
        }
        if let Self::SetViewport { to } = self {
            if !to.is_valid() {
                return Err(MalformedIntent::InvalidViewport.into());
            }
            document.slot_mut(graph).view.viewport = to;
            return Ok(());
        }
        if let Self::ReplaceNode {
            node_id,
            with,
            remap,
        } = self
        {
            return replace(
                document,
                graph,
                library,
                ReplaceNode {
                    node_id,
                    with,
                    remap,
                },
                steps,
            );
        }
        let Some(step) = self.into_step(document, graph, library)? else {
            return Ok(());
        };
        // Read off the removal's own record, which captured every wire it ends.
        let fed: Vec<InputPort> = match &step {
            GraphStep::Node(node) => node.fed_inputs().collect(),
            _ => Vec::new(),
        };
        let step = UndoStep::Graph { graph, step };
        if step.is_noop() {
            return Ok(());
        }
        step.apply(document);
        steps.push(step);
        for input in fed {
            let graphs = &document.graphs;
            if let Some(to) =
                unwired::binding(graphs.graph(graph), graphs.scope(library, graph), input)
            {
                Self::SetInput {
                    input,
                    to: Some(to),
                }
                .commit(document, graph, library, steps)?;
            }
        }
        Ok(())
    }
}

/// The parts of a [`GraphIntent::ReplaceNode`].
#[derive(Debug)]
struct ReplaceNode {
    node_id: NodeId,
    with: Node,
    remap: NodeRemap,
}

/// Commit a replace: the node's removal with its wires' routes, then the record
/// [`CoreGraph::replaced`] makes of it, as two steps of one entry. A node the graph no longer
/// holds is a stale intent, and so is a `with` of a compound the set lost; one of a func the
/// library lacks, a boundary node, or a placement the set refuses is refused.
fn replace(
    document: &mut Document,
    graph_id: GraphId,
    library: &Library,
    replace: ReplaceNode,
    steps: &mut Vec<UndoStep>,
) -> Result<(), IntentError> {
    let ReplaceNode {
        node_id,
        with,
        remap,
    } = replace;
    validate::non_nil_node(node_id, Role::RemoveNode)?;
    let Some(entry) = NodeEntry::capture(document, graph_id, node_id) else {
        return Ok(());
    };
    let (graph, view) = (document.graphs.graph(graph_id), document.view(graph_id));
    let scope = document.graphs.scope(library, graph_id);
    if validate::resolving_node(scope, &with)?.is_none() {
        return Ok(());
    }
    if with.boundary().is_some()
        || graph
            .find(node_id)
            .is_some_and(|node| node.boundary().is_some())
    {
        return Err(EditRefusal::BoundaryNode.into());
    }
    document
        .graphs
        .admit_replacement(graph_id, node_id, &with)
        .map_err(EditRefusal::Placement)?;
    let record = graph.replaced(scope, node_id, with, &remap);
    let mut ties = TiesDraft::new(view);
    ties.release(entry.wires());
    ties.release(entry.ghost_wires());
    let insertion = SetNode::insertion_in_place(&entry, record);
    for step in [
        GraphStep::Node(Box::new(SetNode::removal(entry, ties.finish()))),
        GraphStep::Node(Box::new(insertion)),
    ] {
        let step = UndoStep::Graph {
            graph: graph_id,
            step,
        };
        step.apply(document);
        steps.push(step);
    }
    Ok(())
}

/// The step that makes `input` hold what `state` says. A wire that leaves its output leaves its
/// ties, a ghost wire as a live one; one to the same output keeps them, as a restored ghost is
/// the wire it was.
fn input_step(view: &GraphView, input: InputPort, state: Change<InputState>) -> GraphStep {
    let mut ties = TiesDraft::new(view);
    if let Some(output) = state.from.output()
        && state.to.output() != Some(output)
    {
        ties.release([WireKey::Data(DataWire { output, input })]);
    }
    GraphStep::Input(Box::new(SetInput {
        input,
        state,
        ties: ties.finish(),
    }))
}

/// [`input_step`] for a subscription.
fn subscription_step(
    view: &GraphView,
    subscription: Subscription,
    state: Change<SubscriptionState>,
) -> GraphStep {
    let mut ties = TiesDraft::new(view);
    if state.from != SubscriptionState::Absent && state.to == SubscriptionState::Absent {
        ties.release([WireKey::Event(subscription)]);
    }
    GraphStep::Subscription(SetSubscription {
        subscription,
        state,
        ties: ties.finish(),
    })
}

/// Put `tie` on each of `wires`' routes, at its crossed piece or past the route's last tie, and
/// return whether it went on any. A wire the graph lost since the line crossed it is passed over,
/// and so is one already through `tie`.
fn insert_routes(
    graph: &CoreGraph,
    ties: &mut TiesDraft<'_>,
    tie: TieId,
    wires: &[RouteInsert],
) -> bool {
    let mut inserted = false;
    for &RouteInsert { wire, at } in wires {
        if !wire.is_held_by(graph) {
            continue;
        }
        let mut steps: Vec<TieId> = ties
            .route(wire)
            .map_or_default(|route| route.iter().copied().collect());
        if steps.contains(&tie) {
            continue;
        }
        steps.insert(at.min(steps.len()), tie);
        ties.set_route(wire, Some(Route::new(steps)));
        inserted = true;
    }
    inserted
}

#[cfg(test)]
pub(crate) mod internals {
    use glam::Vec2;
    use scenarium::{GraphId, Library, Node, NodeId, Wiring};

    use crate::core::document::Document;
    use crate::core::edit::error::{IntentError, MalformedIntent};
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::step::undo_step::UndoStep;

    impl GraphIntent {
        /// [`Self::commit`] on the main graph of an intent that commits at most one step.
        pub(crate) fn commit_one(
            self,
            document: &mut Document,
            library: &Library,
        ) -> Result<Option<UndoStep>, MalformedIntent> {
            let mut steps = Vec::new();
            match self.commit(document, GraphId::Main, library, &mut steps) {
                Ok(()) | Err(IntentError::Refused(_)) => {}
                Err(IntentError::Malformed(malformed)) => return Err(malformed),
            }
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
