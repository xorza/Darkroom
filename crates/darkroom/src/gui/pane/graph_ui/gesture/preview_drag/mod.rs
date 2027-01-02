//! Ctrl+drag off an output port: spawn a preview node already reading that port and drag it under
//! the cursor in the same gesture.
//!
//! The one-gesture counterpart to the port menu's "Add preview"
//! ([`crate::gui::pane::graph_ui::node_ui::port_row`]); both build their intents through
//! [`PreviewSpawn::intents`]. Once the node exists this is an ordinary node drag, so the
//! after-the-latch half is
//! [`GroupDrag`](crate::gui::pane::graph_ui::gesture::group_drag::GroupDrag)'s.

use std::rc::Rc;

use palantir::Modifiers;
use scenarium::{NodeId, OutputPort};

use crate::core::document::item_id::ItemId;
use crate::core::document::port_ref::PortRef;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::core::edit::preview_spawn::PreviewSpawn;
use crate::core::preview_func;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::gesture::group_drag::{Grab, GrabStart};

/// Whether a drag off a port that began with `mods` held spawns a preview of an output, and is not
/// a wire.
pub(crate) const fn is_chord(mods: Modifiers) -> bool {
    mods.contains(Modifiers::CTRL)
}

/// The preview a drag off `output` starts, or `None`: the grab of the preview node it spawns, and
/// the edits that spawn it, which join the drag's gesture so an Esc takes the spawn back with the
/// drag (`crates/darkroom/AGENTS.md`, "Undo", "A held gesture is one entry, and Esc takes it back
/// whole").
pub(crate) fn start(ctx: CanvasCtx<'_>, output: OutputPort) -> Option<GrabStart> {
    let graph_ctx = ctx.graph_ctx();
    if !graph_ctx.contains(output.node_id) {
        return None;
    }
    let func = preview_func::registered(graph_ctx.app.library)?;
    // A port that hasn't measured has no position to start from, so no node is created, rather
    // than stranding a card at the canvas origin.
    let geometry = &ctx.scene().geometry;
    let center = geometry.center(graph_ctx.view(), PortRef::from(output))?;
    let node_id = NodeId::unique();
    // A brand-new node is in no selection yet, so it drags alone; started at the port, so it grows
    // out of the circle.
    Some(GrabStart {
        grab: Grab {
            item: ItemId::Node(node_id),
            members: Rc::from([DragStart {
                item: ItemId::Node(node_id),
                pos: center,
            }]),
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

#[cfg(test)]
mod tests;
