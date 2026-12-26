//! [`GraphView`]: how the editor places, stacks and frames the graph.

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use glam::Vec2;
use scenarium::{Graph as CoreGraph, NodeId};
use serde::{Deserialize, Serialize};

use crate::core::document::error::GraphViewValidationError;
use crate::core::document::item_id::ItemId;
use crate::core::document::reconciled::ViewRepair;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::viewport::Viewport;
use crate::core::document::wire_key::WireKey;

/// The farthest a loaded position lies from the origin on an axis: 2²⁴, past which an `f32` no
/// longer holds each whole pixel. Far under it the canvas's arithmetic overflows nothing.
const POS_MAX: f32 = 16_777_216.0;

fn is_reachable(pos: Vec2) -> bool {
    pos.x.abs() <= POS_MAX && pos.y.abs() <= POS_MAX
}

/// Where one node body sits and how far forward it paints.
///
/// Stacking is a value, not an entry's position in an ordered map, so [`GraphView`] derives its
/// equality and serde, and [`SetDepth`](crate::core::edit::step::set_depth::SetDepth) is a field
/// write instead of a reorder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NodePlacement {
    /// Canvas-world position of the body's top-left corner.
    pub(crate) pos: Vec2,
    /// Paint depth: higher paints later, so it sits in front. Equal depths break by `NodeId`.
    pub(crate) z: u32,
}

/// One entry of a [`GraphView::paint_order`] sweep, sorted by depth, then id.
///
/// The id makes the order total, as several nodes share the seed `z` of 0. Carrying the placement
/// keeps the sort, and the draw's cull of each node, from looking it up again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StackedNode {
    pub(crate) node_id: NodeId,
    pub(crate) placement: NodePlacement,
}

/// Editor-side view metadata for one graph of the document; the graph data lives in the core
/// `Graph`.
///
/// Everything here is saved. Ctrl+Z walks the selection with the structural edits but not the
/// camera (`crates/darkroom/AGENTS.md`, "The camera is outside the undo history").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GraphView {
    /// Exactly one entry per graph node and per ghost node, enforced by [`Self::validate`].
    /// Order-insensitive: paint order rides in [`NodePlacement::z`]; see [`Self::paint_order`].
    pub(crate) node_placements: BTreeMap<NodeId, NodePlacement>,
    /// Each tie is named by at least one route.
    pub(crate) ties: BTreeMap<TieId, Tie>,
    /// The route of each tied wire, keyed by both of its ends; an untied wire has none.
    pub(crate) routes: BTreeMap<WireKey, Route>,
    pub(crate) viewport: Viewport,
    /// A `BTreeSet`, so equality and serialization are order-independent.
    pub(crate) selected: BTreeSet<ItemId>,
}

impl GraphView {
    /// A fresh view over `graph`: one default placement per node, no ties, nothing selected.
    pub(crate) fn new(graph: &CoreGraph) -> Self {
        Self {
            node_placements: graph
                .iter()
                .map(|node| (node.node_id, NodePlacement::default()))
                .collect(),
            ..Self::default()
        }
    }

    /// The nodes back-to-front into `out`, which is cleared first: the only place stacking is
    /// resolved. A caller-owned buffer, as the per-frame draw would otherwise allocate one per
    /// pane per frame.
    pub(crate) fn paint_order(&self, out: &mut Vec<StackedNode>) {
        out.clear();
        out.reserve_exact(self.node_placements.len());
        out.extend(
            self.node_placements
                .iter()
                .map(|(&node_id, &placement)| StackedNode { node_id, placement }),
        );
        out.sort_unstable_by_key(|node| (node.placement.z, node.node_id));
    }

    /// The one node the selection holds, ties aside, or `None` for none or several.
    pub(crate) fn only_selected_node(&self) -> Option<NodeId> {
        let mut nodes = self.selected.iter().filter_map(|item| item.node());
        let node_id = nodes.next()?;
        nodes.next().is_none().then_some(node_id)
    }

    /// The depth that puts a node in front of every other: one past the maximum, so a raise never
    /// renumbers its neighbours.
    pub(crate) fn front_z(&self) -> u32 {
        self.node_placements
            .values()
            .map(|placement| placement.z)
            .max()
            .map_or(0, |top| top.saturating_add(1))
    }

    /// The depth that puts `node_id` in front of every other node, or its own when it already
    /// paints last. Of two equal depths the higher id is in front. `None` without a placement.
    pub(crate) fn raised_z(&self, node_id: NodeId) -> Option<u32> {
        let own = self.node_placements.get(&node_id)?.z;
        let top_other = self
            .node_placements
            .iter()
            .filter(|(id, _)| **id != node_id)
            .map(|(id, placement)| (placement.z, *id))
            .max();
        Some(match top_other {
            Some((top_z, top_id)) if (top_z, top_id) > (own, node_id) => top_z.saturating_add(1),
            _ => own,
        })
    }

    /// Make this view one of `held`, handing `push` each change: reset a bad viewport, drop stale
    /// placements, reset positions no canvas reaches, place unplaced nodes at the origin, repair
    /// the ties, and drop stale selection entries. Afterwards [`Self::validate`] holds.
    pub(crate) fn repair(&mut self, held: &CoreGraph, push: &mut impl FnMut(ViewRepair)) {
        if !self.viewport.is_valid() || !is_reachable(self.viewport.pan) {
            self.viewport = Viewport::default();
            push(ViewRepair::ViewportReset);
        }
        let placements = &mut self.node_placements;
        placements.retain(|&node_id, _| {
            let kept = held.holds(node_id);
            if !kept {
                push(ViewRepair::PlacementDropped { node_id });
            }
            kept
        });
        for (&node_id, placement) in placements.iter_mut() {
            if !is_reachable(placement.pos) {
                placement.pos = Vec2::ZERO;
                push(ViewRepair::PosReset { node_id });
            }
        }
        let mut unplaced: Vec<NodeId> = held
            .iter()
            .map(|node| node.node_id)
            .chain(held.ghost_nodes().map(|(node_id, _)| node_id))
            .filter(|node_id| !placements.contains_key(node_id))
            .collect();
        unplaced.sort_unstable();
        for node_id in unplaced {
            placements.insert(node_id, NodePlacement::default());
            push(ViewRepair::Placed { node_id });
        }
        self.repair_ties(held, push);
        let mut selected = mem::take(&mut self.selected);
        selected.retain(|&item| {
            let kept = self.holds(item);
            if !kept {
                push(ViewRepair::SelectionDropped { item });
            }
            kept
        });
        self.selected = selected;
    }

    /// Drop each route to a wire the graph does not hold, each step to no tie or repeated, and each
    /// empty route; then drop each tie no route names, reset ties no canvas reaches to the origin, and
    /// free each pinned angle outside `[0, 360)`.
    fn repair_ties(&mut self, held: &CoreGraph, push: &mut impl FnMut(ViewRepair)) {
        let Self { ties, routes, .. } = self;
        routes.retain(|&wire, route| {
            if !wire.is_held_by(held) {
                push(ViewRepair::RouteDropped { wire });
                return false;
            }
            let mut steps: Vec<TieId> = Vec::with_capacity(route.iter().len());
            for &tie in route.iter() {
                if !ties.contains_key(&tie) {
                    push(ViewRepair::RouteStepDropped { wire, tie });
                } else if steps.contains(&tie) {
                    push(ViewRepair::RouteStepRepeated { wire, tie });
                } else {
                    steps.push(tie);
                }
            }
            if steps.is_empty() {
                push(ViewRepair::EmptyRouteDropped { wire });
                return false;
            }
            if steps.len() != route.iter().len() {
                *route = Route::new(steps);
            }
            true
        });
        let routed: BTreeSet<TieId> = routes.values().flatten().copied().collect();
        ties.retain(|&tie, placed| {
            if !routed.contains(&tie) {
                push(ViewRepair::TieDropped { tie });
                return false;
            }
            if !is_reachable(placed.pos) {
                placed.pos = Vec2::ZERO;
                push(ViewRepair::TiePosReset { tie });
            }
            if !placed.angle.is_valid() {
                placed.angle = TieAngle::Auto;
                push(ViewRepair::TieAngleFreed { tie });
            }
            true
        });
    }

    pub(super) fn validate(&self, graph: &CoreGraph) -> Result<(), GraphViewValidationError> {
        if !self.viewport.is_valid() {
            return Err(GraphViewValidationError::InvalidViewport);
        }

        for (node_id, placement) in &self.node_placements {
            if !placement.pos.is_finite() {
                return Err(GraphViewValidationError::NonFinitePos { node_id: *node_id });
            }
        }
        // Keys are unique and a graph's nodes and ghost nodes are disjoint, so the count plus
        // membership prove the view places exactly their node set.
        if self.node_placements.len() != graph.len() + graph.ghost_nodes().len() {
            return Err(GraphViewValidationError::NodeCount);
        }
        let ids = graph
            .iter()
            .map(|node| node.node_id)
            .chain(graph.ghost_nodes().map(|(node_id, _)| node_id));
        for node_id in ids {
            if !self.node_placements.contains_key(&node_id) {
                return Err(GraphViewValidationError::MissingNode { node_id });
            }
        }
        self.validate_ties(graph)?;
        if let Some(&item) = self.selected.iter().find(|&&item| !self.holds(item)) {
            return Err(GraphViewValidationError::MissingSelectedItem { item });
        }
        Ok(())
    }

    /// Check that each route names a wire `graph` holds and keeps the route's rules, each step
    /// names a tie, and each tie holds a wire and sits where a canvas can draw it.
    fn validate_ties(&self, graph: &CoreGraph) -> Result<(), GraphViewValidationError> {
        for (&wire, route) in &self.routes {
            if !wire.is_held_by(graph) {
                return Err(GraphViewValidationError::RouteToNoWire { wire });
            }
            route
                .check()
                .map_err(|source| GraphViewValidationError::Route { wire, source })?;
            if let Some(&tie) = route.iter().find(|tie| !self.ties.contains_key(tie)) {
                return Err(GraphViewValidationError::RouteToNoTie { wire, tie });
            }
        }
        for (&tie, placed) in &self.ties {
            if !self.routes.values().flatten().any(|&routed| routed == tie) {
                return Err(GraphViewValidationError::UnroutedTie { tie });
            }
            if !placed.pos.is_finite() {
                return Err(GraphViewValidationError::NonFiniteTiePos { tie });
            }
            if !placed.angle.is_valid() {
                return Err(GraphViewValidationError::InvalidTieAngle { tie });
            }
        }
        Ok(())
    }

    /// Each tie whose every wire has both end nodes among those `holds` answers for, in id order:
    /// the ties a drag or a duplicate of those nodes takes with them. `crates/darkroom/AGENTS.md`,
    /// "Wire ties", "A node set takes the ties inside it", holds the decision.
    pub(crate) fn ties_within(&self, holds: impl Fn(NodeId) -> bool) -> Vec<TieId> {
        // Every tie holds a wire, so a tie no outside wire names has only inside ones.
        let outside: BTreeSet<TieId> = self
            .routes
            .iter()
            .filter(|(wire, _)| !wire.ends().into_iter().all(&holds))
            .flat_map(|(_, route)| route.iter().copied())
            .collect();
        self.ties
            .keys()
            .copied()
            .filter(|tie| !outside.contains(tie))
            .collect()
    }

    /// Where `item` sits: a node body's top-left corner or a tie's center.
    pub(crate) fn pos(&self, item: ItemId) -> Option<Vec2> {
        match item {
            ItemId::Node(node_id) => self.node_placements.get(&node_id).map(|placed| placed.pos),
            ItemId::Tie(tie) => self.ties.get(&tie).map(|placed| placed.pos),
        }
    }

    pub(crate) fn holds(&self, item: ItemId) -> bool {
        match item {
            ItemId::Node(node_id) => self.node_placements.contains_key(&node_id),
            ItemId::Tie(tie) => self.ties.contains_key(&tie),
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use scenarium::{EventPort, InputPort, NodeId, OutputPort, PortId};

    use crate::core::document::error::{GraphViewValidationError, RouteError};
    use crate::core::document::graph_view::{GraphView, NodePlacement};
    use crate::core::document::internals::DocumentFixture;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::route::Route;
    use crate::core::document::tie::{TieAngle, TieId};
    use crate::core::document::wire_key::{DataWire, WireKey};

    type Fault<'a> = (
        &'a str,
        &'a dyn Fn(&mut GraphView),
        GraphViewValidationError,
    );

    /// One node selected, with ties or without, is the only one; none and two give none.
    #[test]
    fn the_only_selected_node_leaves_ties_aside() {
        let [a, b] = [NodeId::unique(), NodeId::unique()].map(ItemId::Node);
        let tie = ItemId::Tie(TieId::unique());
        for (selected, expected) in [
            (vec![], None),
            (vec![a], a.node()),
            (vec![a, tie], a.node()),
            (vec![a, b], None),
            (vec![tie], None),
        ] {
            let view = GraphView {
                selected: selected.iter().copied().collect(),
                ..GraphView::default()
            };
            assert_eq!(view.only_selected_node(), expected, "{selected:?}");
        }
    }

    /// A tie on a data wire and an event wire, selected, passes; each rule broken alone fails
    /// with its own case. A pinned angle passes at 0 and just under 360, and fails at 360 and NaN.
    #[test]
    fn validation_holds_routes_and_ties_to_the_graph() {
        let mut fixture = DocumentFixture::default();
        let [a, b] = [0.0, 220.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
        let data = fixture.wire(
            OutputPort::new(a, PortId::new(1)),
            InputPort::new(b, PortId::new(1)),
        );
        let event = fixture.subscribe(EventPort::new(a, PortId::new(1)), b);
        let tie = fixture.tie(Vec2::new(110.0, 0.0), [data, event]);
        let DocumentFixture { mut document, .. } = fixture;
        document.main_view.selected.insert(ItemId::Tie(tie));
        let graph = document.graphs.main();
        let valid = document.main_view.clone();
        valid.validate(graph).unwrap();

        let ghost = TieId::unique();
        let other_output = WireKey::Data(DataWire {
            output: OutputPort::new(b, PortId::new(1)),
            input: InputPort::new(b, PortId::new(1)),
        });
        let with = |change: &dyn Fn(&mut GraphView)| {
            let mut view = valid.clone();
            change(&mut view);
            view.validate(graph)
        };
        let route = |ties: &[TieId]| Route::unchecked(ties.iter().copied());
        for degrees in [0.0, 359.9] {
            with(&|view| view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(degrees))
                .unwrap();
        }
        let cases: [Fault<'_>; 9] = [
            (
                "a route keyed by the input and another output",
                &|view| {
                    view.routes.insert(other_output, route(&[tie]));
                },
                GraphViewValidationError::RouteToNoWire { wire: other_output },
            ),
            (
                "an empty route",
                &|view| {
                    view.routes.insert(data, route(&[]));
                },
                GraphViewValidationError::Route {
                    wire: data,
                    source: RouteError::Empty,
                },
            ),
            (
                "a route through one tie twice",
                &|view| {
                    view.routes.insert(data, route(&[tie, tie]));
                },
                GraphViewValidationError::Route {
                    wire: data,
                    source: RouteError::RepeatedTie { tie },
                },
            ),
            (
                "a step to no tie",
                &|view| {
                    view.routes.insert(data, route(&[tie, ghost]));
                },
                GraphViewValidationError::RouteToNoTie {
                    wire: data,
                    tie: ghost,
                },
            ),
            (
                "a tie with no wire",
                &|view| {
                    let copy = view.ties[&tie];
                    view.ties.insert(ghost, copy);
                },
                GraphViewValidationError::UnroutedTie { tie: ghost },
            ),
            (
                "a tie at no finite position",
                &|view| view.ties.get_mut(&tie).unwrap().pos.x = f32::INFINITY,
                GraphViewValidationError::NonFiniteTiePos { tie },
            ),
            (
                "a tie pinned to 360",
                &|view| view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(360.0),
                GraphViewValidationError::InvalidTieAngle { tie },
            ),
            (
                "a tie pinned to NaN",
                &|view| view.ties.get_mut(&tie).unwrap().angle = TieAngle::Pinned(f32::NAN),
                GraphViewValidationError::InvalidTieAngle { tie },
            ),
            (
                "a selected tie the view does not hold",
                &|view| {
                    view.selected.insert(ItemId::Tie(ghost));
                },
                GraphViewValidationError::MissingSelectedItem {
                    item: ItemId::Tie(ghost),
                },
            ),
        ];
        for (what, change, expected) in cases {
            assert_eq!(with(change), Err(expected), "{what}");
        }
    }

    /// Paint order is total over `(z, NodeId)`, so nodes sharing the seed depth come out in a
    /// fixed sequence, and `front_z` puts a raise past every one of them.
    #[test]
    fn paint_order_is_total_and_front_z_clears_every_item() {
        let mut view = GraphView::default();
        assert_eq!(view.front_z(), 0, "an empty view seeds at zero");

        let (low, high) = (NodeId::from_u128(1), NodeId::from_u128(2));
        view.node_placements.insert(high, NodePlacement::default());
        view.node_placements.insert(low, NodePlacement::default());
        let mut order = Vec::new();
        view.paint_order(&mut order);
        assert_eq!(
            order
                .iter()
                .map(|node_id| node_id.node_id)
                .collect::<Vec<_>>(),
            [low, high],
            "equal depths break by id, not by insertion"
        );

        assert_eq!(view.front_z(), 1, "one past the shared depth of zero");
        view.node_placements.get_mut(&low).unwrap().z = view.front_z();
        view.paint_order(&mut order);
        assert_eq!(
            order
                .iter()
                .map(|node_id| node_id.node_id)
                .collect::<Vec<_>>(),
            [high, low],
            "raising the lower id lifts it past the higher one"
        );
        assert_eq!(view.front_z(), 2, "and the next raise clears that one too");
    }
}
