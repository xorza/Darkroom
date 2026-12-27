//! Ctrl+drag off an output port: spawn a preview node already reading that port and drag it under
//! the cursor in the same gesture.
//!
//! The one-gesture counterpart to the port menu's "Add preview"
//! ([`crate::gui::pane::graph_ui::node_ui::port_row`]); both build their intents through
//! [`PreviewSpawn::intents`]. Once the node exists this is an ordinary node drag, so the
//! after-the-latch half is
//! [`GroupDrag`](crate::gui::pane::graph_ui::gesture::group_drag::GroupDrag)'s.
//!
//! [`WireUi`](crate::gui::pane::graph_ui::gesture::wire_ui) drops the output column from its own
//! latch candidates under the same modifier ([`modifier_held`]), so exactly one controller claims
//! the press.

use std::rc::Rc;

use crate::gui::ui_action::Ui;
use glam::Vec2;
use palantir::Modifiers;
use scenarium::{Binding, Func, GraphId, InputPort, Library, NodeId, OutputPort, Wiring};

use crate::core::document::item_id::ItemId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::edit::plan::Plan;
use crate::core::preview_func;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::gesture::group_drag::{Grab, GrabStart};
use crate::gui::pane::graph_ui::wid;

/// Whether the modifier reserving an output-port drag for spawning a preview is held. The one
/// place that chord is decided: [`start`] claims an output drag under it and `WireUi` drops the
/// output column under the same condition, so the two cannot both claim, or neither.
pub(crate) fn modifier_held(ui: &mut Ui) -> bool {
    ui.modifiers().contains(Modifiers::CTRL)
}

/// The preview a Ctrl+drag off an output port starts this frame, or `None`: the grab of the
/// preview node it spawns, for the canvas's one group drag to latch, and the edits that spawn it,
/// which join the drag's gesture so an Esc takes the spawn back with the drag
/// (`crates/darkroom/AGENTS.md`, "Undo", "A held gesture is one entry, and Esc takes it back
/// whole"). Asked only while no drag is in flight.
pub(crate) fn start(ui: &mut Ui, ctx: CanvasCtx<'_>) -> Option<GrabStart> {
    let (graph_ctx, geometry) = (ctx.graph_ctx(), ctx.geometry());
    if !modifier_held(ui) {
        return None;
    }
    let port = geometry.ports.started_drag()?;
    let output = port.output_port()?;
    if !graph_ctx.contains(port.node_id) {
        return None;
    }
    let func = preview_func::registered(graph_ctx.library())?;
    // A port that hasn't measured has no position to start from, so no node is created, rather
    // than stranding a card at the canvas origin.
    let center = geometry.ports.center(graph_ctx.view(), port)?;
    let node_id = NodeId::unique();
    // A brand-new node is in no selection yet, so it drags alone. The anchor is the port circle,
    // the widget that owns this press, as the node has no response to poll yet; started there, so
    // it grows out of the circle.
    Some(GrabStart {
        grab: Grab {
            item: ItemId::Node(node_id),
            held_by: ItemId::Node(port.node_id),
            members: Rc::from([DragStart {
                item: ItemId::Node(node_id),
                pos: center,
            }]),
            handle: wid::port_circle(ctx.graph_ctx().graph(), port),
        },
        joined: PreviewSpawn {
            port: output,
            pos: center,
            node_id,
        }
        .intents(func)
        .into(),
    })
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewSpawn {
    pub(crate) port: OutputPort,
    pub(crate) pos: Vec2,
    pub(crate) node_id: NodeId,
}

impl PreviewSpawn {
    /// A new preview of `port` at `pos` in `graph`; `None` where the library holds no preview func.
    pub(crate) fn plan(
        library: &Library,
        graph: GraphId,
        port: OutputPort,
        pos: Vec2,
    ) -> Option<Plan> {
        let func = preview_func::registered(library)?;
        let node_id = NodeId::unique();
        let mut plan = Plan::default();
        plan.graph(graph, Self { port, pos, node_id }.intents(func));
        Some(plan)
    }

    /// The two intents that spawn the preview `func` declares, together so one undo removes node
    /// and wire.
    pub(crate) fn intents(self, func: &Func) -> [GraphIntent; 2] {
        let Self { port, pos, node_id } = self;
        [
            GraphIntent::AddNode {
                pos,
                node_id,
                node: func.into(),
                bindings: Wiring::defaults(node_id, func.ports()),
            },
            GraphIntent::SetInput {
                input: InputPort::new(
                    node_id,
                    func.inputs()
                        .first()
                        .expect("a preview func takes the previewed value first")
                        .id,
                ),
                to: Some(Binding::Wire(port)),
            },
        ]
    }
}

#[cfg(test)]
mod tests;
