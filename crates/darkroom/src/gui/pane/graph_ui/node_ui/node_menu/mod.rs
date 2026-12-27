//! The menu a right-click on a node opens.

use palantir::{Configure, Menu, SizeSpec};
use scenarium::NodeId;

use crate::gui::command_menu::{self, NODE_MENU, Unavailable};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::{Ui, UiAction};

/// Records the menu of `node_id` while it is open: the selection's commands, [`NODE_MENU`]. The
/// right-click that opens it selects its node first, so each row acts on what the menu opened on,
/// and a row whose command the selection does not take is left out. An instance also lists its
/// compound's commands: Open, Expand, Make Unique, Make Local while it follows the library, and
/// Locked.
pub(super) fn show(ui: &mut Ui, graph_ctx: GraphCtx<'_>, node_id: NodeId) {
    let graph = graph_ctx.graph();
    Menu::for_id(wid::body(graph, node_id))
        .size(SizeSpec::HUG)
        .show(ui, |ui| {
            command_menu::record(
                ui,
                NODE_MENU,
                graph_ctx,
                Unavailable::Hidden,
                move |command, click| UiAction::PaneCommand {
                    graph,
                    command,
                    at: click.at,
                },
            );
        });
}

#[cfg(test)]
mod tests;
