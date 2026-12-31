//! What a press or a click on the canvas does, once no drag holds the pointer.

use std::collections::BTreeSet;

use palantir::{Click, Menu, Modifiers, PointerButton, UiCommands};
use scenarium::{Binding, InputPort, InputState, Node};

use crate::core::document::item_id::ItemId;
use crate::core::document::navigation::Navigation;
use crate::core::document::tie::TieAngle;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::gui::frame::canvas_action::{ClickTarget, PressAction};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::pane::graph_ui::palette::{PaletteAsk, Purpose};
use crate::gui::pane::graph_ui::wid;
use crate::gui::stage::Stage;

/// Does what `action` asks; a click that adds a node asks for the palette.
pub(crate) fn answer(
    action: PressAction,
    stage: &mut Stage<'_, GraphCtx<'_>>,
) -> Option<PaletteAsk> {
    let graph_ctx = stage.ctx;
    let graph = graph_ctx.graph();
    let out = &mut stage.out.document;
    match action {
        PressAction::Click { on, button, click } => {
            return self::click(on, button, click, graph_ctx, stage.commands, out);
        }
        PressAction::Select { item, mode } => {
            if graph_ctx.view().holds(item) {
                out.extend_graph(graph, GraphIntent::click(mode, graph_ctx.selected(), item));
            }
        }
        PressAction::ToggleBinding(port) => {
            out.extend_graph(graph, toggled_binding(graph_ctx, port));
        }
        PressAction::ClearConsumers(output) => {
            let consumers = graph_ctx
                .wires()
                .filter(|(_, producer)| *producer == output);
            out.extend_graph(
                graph,
                consumers.map(|(consumer, _)| GraphIntent::set_input(consumer, None)),
            );
        }
        PressAction::FreeAngle(tie) => {
            if graph_ctx.view().ties.contains_key(&tie) {
                let angle = TieAngle::Auto;
                out.push_graph(graph, GraphIntent::SetTieAngle { tie, angle });
            }
        }
        PressAction::OpenPortMenu { menu, at } => Menu::open_at(stage.commands, menu, at),
    }
    None
}

fn click(
    on: ClickTarget,
    button: PointerButton,
    click: Click,
    graph_ctx: GraphCtx<'_>,
    commands: &mut UiCommands,
    out: &mut DocumentQueue,
) -> Option<PaletteAsk> {
    let graph = graph_ctx.graph();
    let item = match on {
        ClickTarget::Canvas => {
            match CanvasGesture::of_click(button, click.count) {
                Some(CanvasGesture::NewNode) => {
                    return Some(PaletteAsk {
                        purpose: Purpose::Add,
                        at: Some(click.at),
                    });
                }
                Some(CanvasGesture::Deselect) if !graph_ctx.selected().is_empty() => {
                    out.push_graph(graph, GraphIntent::clear_selection());
                }
                _ => {}
            }
            return None;
        }
        ClickTarget::Item(item) => item,
    };
    if !graph_ctx.view().holds(item) {
        return None;
    }
    if button == PointerButton::Right {
        let trigger = match item {
            ItemId::Node(node_id) => wid::body(graph, node_id),
            ItemId::Tie(tie) => wid::tie_body(graph, tie),
        };
        Menu::open_at(commands, trigger, click.at);
        // The menu's picks act on the selection, so it takes in the item first.
        if !graph_ctx.is_selected(item) {
            let to = BTreeSet::from([item]);
            out.push_graph(graph, GraphIntent::SetSelection { to });
        }
        return None;
    }
    // A double click on an instance enters its compound; its first click selected it.
    if click.count == 2
        && let ItemId::Node(node) = item
        && let Some(compound) = graph_ctx.body().find(node).and_then(Node::compound)
    {
        out.navigate(Navigation::Enter {
            compound,
            through: graph_ctx.through().map(|path| path.child(node)),
        });
        return None;
    }
    let mode = ClickMode::with_shift(click.mods.contains(Modifiers::SHIFT));
    out.extend_graph(graph, GraphIntent::click(mode, graph_ctx.selected(), item));
    None
}

/// Clears what `port` holds, a ghost included, or gives a bare one its default constant, where it
/// takes one.
fn toggled_binding(graph_ctx: GraphCtx<'_>, port: InputPort) -> Option<GraphIntent> {
    let node = graph_ctx.node(port.node_id)?;
    match graph_ctx.body().input_state(port) {
        InputState::Unbound => {
            let default = node.input(port.port)?.default()?;
            Some(GraphIntent::set_input(port, Binding::Const(default)))
        }
        InputState::Live(_) | InputState::Ghost(_) => Some(GraphIntent::set_input(port, None)),
    }
}
