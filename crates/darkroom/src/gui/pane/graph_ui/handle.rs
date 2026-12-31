//! The rows of what a drag or a click on a graph pane takes hold of.

use palantir::{PointerButton, Response};
use scenarium::GraphId;

use crate::core::document::item_id::ItemId;
use crate::gui::frame::canvas_action::{CanvasAction, ClickTarget, PressAction};
use crate::gui::frame::grip::Grip;
use crate::gui::ui_action::{Ui, UiAction};

/// A left drag on `shown` holds `grip`.
pub(super) fn drags<E>(ui: &mut Ui, shown: Response<E>, graph: GraphId, grip: Grip) {
    dragged_by(ui, shown, graph, grip, PointerButton::Left);
}

/// `shown` is the bare canvas of `graph`: each button drags on it, and both clicks land.
pub(super) fn canvas(ui: &mut Ui, shown: Response, graph: GraphId) {
    for button in [
        PointerButton::Left,
        PointerButton::Right,
        PointerButton::Middle,
    ] {
        dragged_by(ui, shown, graph, Grip::Canvas(button), button);
    }
    clicks(ui, shown, graph, ClickTarget::Canvas);
    shown.on_scroll(ui, move |scroll| UiAction::Canvas {
        graph,
        action: CanvasAction::Scroll(scroll),
    });
}

/// `shown` stands for `item`, a node's body or a tie's band: a left drag moves it, and both clicks
/// land.
pub(super) fn item(ui: &mut Ui, shown: Response, graph: GraphId, item: ItemId) {
    drags(ui, shown, graph, Grip::Item(item));
    clicks(ui, shown, graph, ClickTarget::Item(item));
}

fn dragged_by<E>(
    ui: &mut Ui,
    shown: Response<E>,
    graph: GraphId,
    grip: Grip,
    button: PointerButton,
) {
    shown.on_drag(ui, button, move |drag| UiAction::Canvas {
        graph,
        action: CanvasAction::Drag { grip, drag },
    });
}

fn clicks(ui: &mut Ui, shown: Response, graph: GraphId, on: ClickTarget) {
    let clicked = move |button| {
        move |click| UiAction::Canvas {
            graph,
            action: CanvasAction::Press(PressAction::Click { on, button, click }),
        }
    };
    shown
        .on_click(ui, clicked(PointerButton::Left))
        .on_right_click(ui, clicked(PointerButton::Right));
}
