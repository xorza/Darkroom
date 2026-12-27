use glam::Vec2;
use scenarium::NodeId;

use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::command_menu::{self, NODE_MENU, Unavailable};
use crate::gui::frame::canvas_action::CanvasMenu;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::gesture::item_menu::ItemMenu;
use crate::gui::ui_action::{Ui, UiAction};

/// Right-click on a node body → a popup of the selection's commands, [`NODE_MENU`]. A right-click
/// selects its node first, so each row acts on what the menu opened on, and a row whose command
/// the selection does not take is left out. An instance also lists its compound's commands: Open,
/// Expand, Make Unique, Make Local while it follows the library, and Locked. The node
/// latch and the popup lifecycle are [`ItemMenu`]'s.
#[derive(Default, Debug)]
pub(crate) struct NodeMenuUi {
    menu: ItemMenu<NodeId>,
}

impl NodeMenuUi {
    pub(crate) const fn reset(&mut self) {
        self.menu.reset();
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.menu.is_open()
    }

    /// See [`ItemMenu::open_on`].
    pub(crate) fn open_on(
        &mut self,
        at: Vec2,
        graph_ctx: GraphCtx<'_>,
        node: NodeId,
    ) -> Option<GraphIntent> {
        self.menu.open_on(at, graph_ctx, node)
    }

    /// Closes the menu of a node that is gone.
    pub(crate) fn settle(&mut self, graph_ctx: GraphCtx<'_>) {
        self.menu.retain(|node_id| graph_ctx.contains(node_id));
    }

    pub(crate) fn record(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>) {
        let graph = graph_ctx.graph();
        self.menu.show(ui, graph, CanvasMenu::Node, |ui, _| {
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
}

#[cfg(test)]
mod tests;
