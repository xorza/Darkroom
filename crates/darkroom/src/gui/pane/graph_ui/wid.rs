//! The widget-id vocabulary of the canvas (a node's subtree and a tie's band) plus the queries
//! keyed by it.
//!
//! Every id under a node is reconstructible from its domain coordinates (the pane's [`GraphId`] and
//! a [`NodeId`], and for per-port widgets a [`PortRef`]), so any pass, and any action
//! ahead of it, reads a widget's last layout without threading a cache.
//!
//! A graph pane is two nested palantir canvases: an **outer** one that fills the pane, paints the
//! backdrop, and routes input no node or port captured; and an **inner** one carrying the pan/zoom
//! [`TranslateScale`](palantir::TranslateScale), under which node bodies, wires and shapes are
//! recorded. The transform between them is
//! [`Viewport::to_world`](crate::core::document::viewport::Viewport::to_world).
//!
//! A leaf, apart from the modules that record the widgets: the geometry rebuild, gestures, test
//! harness and inspector all derive ids here for widgets they never record.
//!
//! # Decisions
//!
//! - **An authored thing is keyed by its graph and its node id, a run-time thing by its program
//!   id**, as a copy of a definition keeps its node ids, so two open panes can hold the same one.

use palantir::WidgetId;
use scenarium::{EventPort, InputPort};
use scenarium::{GraphId, NodeId, TriggerPort};

use crate::core::document::graph_view::GraphView;
use crate::core::document::port_ref::PortRef;
use crate::core::document::tie::TieId;
use crate::core::document::wire_key::WireKey;
use crate::gui::theme::hover::Hover;
use crate::gui::ui_action::Ui;

/// The outer (pan-capture) canvas.
pub(crate) fn outer_canvas(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.canvas.outer", graph))
}

pub(super) fn canvas_dots(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.canvas.dots", graph))
}

/// The inner (transformed) canvas, the widget seed and the pre-transform origin of wire draws.
pub(super) fn inner_canvas(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.canvas.inner", graph))
}

/// A node-keyed widget id under `tag`, in the pane of `graph`: a copy of a definition keeps its
/// node ids, so two panes can show a node under one id.
pub(super) fn of_node(tag: &'static str, graph: GraphId, node_id: NodeId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.node", graph, tag, node_id))
}

/// A port-keyed widget id: [`of_node`] keyed by side and port id as well.
pub(super) fn of_port(tag: &'static str, graph: GraphId, port: PortRef) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.node", graph, tag, port))
}

/// An event-keyed widget id: [`of_node`] keyed by the event's id as well.
pub(super) fn of_event(tag: &'static str, graph: GraphId, event: EventPort) -> WidgetId {
    WidgetId::from_hash((
        "darkroom.graph.node",
        graph,
        tag,
        event.node_id,
        event.event,
    ))
}

/// A trigger-keyed widget id: [`of_node`] keyed by the trigger as well.
fn of_trigger(tag: &'static str, graph: GraphId, trigger: TriggerPort) -> WidgetId {
    WidgetId::from_hash((
        "darkroom.graph.node",
        graph,
        tag,
        trigger.node_id,
        trigger.trigger,
    ))
}

/// The node's outer body panel, probed by the wire breaker and the geometry rebuild.
pub(crate) fn body(graph: GraphId, node_id: NodeId) -> WidgetId {
    of_node("body", graph, node_id)
}

/// A node's footer, under its ports. No widget takes a press in the middle of it, past the run
/// status at its left, so a press there grabs the body.
pub(crate) fn footer(graph: GraphId, node_id: NodeId) -> WidgetId {
    of_node("footer", graph, node_id)
}

/// A node's inline title-rename editor and its idle label, so the same id is recorded across
/// the swap.
pub(crate) fn rename(graph: GraphId, node_id: NodeId) -> WidgetId {
    of_node("title_rename", graph, node_id)
}

pub(crate) fn port_circle(graph: GraphId, port: PortRef) -> WidgetId {
    of_port("port_circle", graph, port)
}

/// A ghost port's hollow dot. An id space of its own, apart from [`port_circle`]: a ghost port
/// is no end a wire drag starts on or snaps to.
pub(super) fn ghost_port(graph: GraphId, port: PortRef) -> WidgetId {
    of_port("ghost_port", graph, port)
}

/// A ghost event's glyph; [`ghost_port`] for an event.
pub(super) fn ghost_event(graph: GraphId, event: EventPort) -> WidgetId {
    of_event("ghost_event", graph, event)
}

pub(crate) fn const_editor(graph: GraphId, input: InputPort) -> WidgetId {
    of_port("const_editor", graph, input.into())
}

/// An input port's cell (circle and label). Answers a double-click on the label area; the
/// circle has its own [`port_circle`] and consumes hits over its own rect.
pub(super) fn input_cell(graph: GraphId, port: PortRef) -> WidgetId {
    of_port("input_cell", graph, port)
}

/// An event port glyph. A separate id space from [`port_circle`], as events are indexed
/// independently of outputs.
pub(crate) fn event_glyph(graph: GraphId, event: EventPort) -> WidgetId {
    of_event("event_glyph", graph, event)
}

/// A trigger's glyph, where a subscription lands: a node's own on its header, or an `Outputs`
/// node's row, so `CanvasGeometry` and `SubscriptionUi` poll its geometry as a wire drop target.
pub(crate) fn trigger_glyph(graph: GraphId, trigger: TriggerPort) -> WidgetId {
    of_trigger("trigger_glyph", graph, trigger)
}

/// A ghost trigger's glyph, where a ghost subscription ends on a trigger its node does not show:
/// a node's own on its header, or an `Outputs` node's ghost row. An id space apart from
/// [`trigger_glyph`], so no subscription drag starts on or snaps to it.
pub(crate) fn ghost_trigger_glyph(graph: GraphId, trigger: TriggerPort) -> WidgetId {
    of_trigger("ghost_trigger_glyph", graph, trigger)
}

pub(crate) fn preview_image(graph: GraphId, node_id: NodeId) -> WidgetId {
    of_node("preview_image", graph, node_id)
}

pub(super) fn view_button(graph: GraphId, node_id: NodeId) -> WidgetId {
    of_node("view_button", graph, node_id)
}

/// The figure of the memory a node's kept output holds, in its footer.
pub(super) fn kept_memory(graph: GraphId, node_id: NodeId) -> WidgetId {
    of_node("kept_memory", graph, node_id)
}

pub(super) fn inspect_button(graph: GraphId, node_id: NodeId) -> WidgetId {
    of_node("inspect_button", graph, node_id)
}

/// The panel around a tie's press targets, its [`tie_tile`]s; it takes no press itself.
pub(super) fn tie_body(graph: GraphId, tie: TieId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.tie", graph, "body", tie))
}

/// One of the squares a press takes a tie by, under its [`tie_body`].
pub(super) fn tie_tile(graph: GraphId, tie: TieId, idx: usize) -> WidgetId {
    tie_body(graph, tie).with(("tile", idx))
}

pub(super) fn tie_knob(graph: GraphId, tie: TieId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.tie", graph, "knob", tie))
}

/// Pointer-over-node for hover-reveal affordances (the const-editor chips). The body response's own
/// `hovered` flag misses most of the node's area, as ports, chips and editors capture the hit, so
/// this asks whether the hover target sits anywhere in the node's subtree. Target-derived, not a
/// raw `pointer_pos` rect test: it changes only when the hover target does, when a repaint is
/// already scheduled, so no `MOVE` subscription is needed, and it is occlusion-aware.
///
/// Resolved against last frame's hover target and cascade, so the answer doesn't depend on where in
/// this frame's record it is asked; the record pass asks once per node, for the subtree that
/// reads it.
pub(crate) fn hover(ui: &Ui, graph: GraphId, node_id: NodeId) -> Hover {
    Hover::from(ui.is_hover_within(body(graph, node_id)))
}

/// The band over the pane of `graph`, a compound's, which the ids of its bars derive from.
pub(crate) fn pane_header(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header", graph))
}

/// The bar at the lower right of the pane of `graph`.
pub(crate) fn zoom_bar(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.zoom_bar", graph))
}

pub(crate) fn zoom_control(graph: GraphId) -> WidgetId {
    zoom_bar(graph).with("zoom")
}

/// Whether a hovered tie lights `wire`: the pointer is over a tie on its route, as a hovered
/// endpoint lights a wire.
pub(super) fn lit_by_tie(ui: &Ui, graph: GraphId, view: &GraphView, wire: WireKey) -> bool {
    view.routes.get(&wire).is_some_and(|route| {
        route
            .iter()
            .any(|&tie| ui.is_hover_within(tie_body(graph, tie)))
    })
}

#[cfg(test)]
mod tests {
    use scenarium::{CompoundId, GraphId, NodeId, PortId};

    use crate::core::document::port_ref::PortRef;
    use crate::core::document::tie::TieId;
    use crate::gui::pane::graph_ui::wid;

    /// A copy of a definition keeps its node ids, so one node id can stand in two panes: each id
    /// derived for a node, port, tie or canvas differs between two graphs and is the same for one
    /// graph asked twice.
    #[test]
    fn one_node_id_in_two_graphs_has_two_sets_of_ids() {
        let (node, tie) = (NodeId::from_u128(7), TieId::from_u128(9));
        let port = PortRef::output(node, PortId::new(1));
        let ids = |graph: GraphId| {
            [
                wid::body(graph, node),
                wid::footer(graph, node),
                wid::rename(graph, node),
                wid::port_circle(graph, port),
                wid::tie_body(graph, tie),
                wid::outer_canvas(graph),
            ]
        };
        let (main, sub) = (GraphId::Main, GraphId::Compound(CompoundId::from_u128(1)));
        assert_eq!(ids(main), ids(main));
        for (in_main, in_sub) in ids(main).into_iter().zip(ids(sub)) {
            assert_ne!(in_main, in_sub);
        }
    }
}
