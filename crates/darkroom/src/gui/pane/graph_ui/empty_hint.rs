//! What an empty graph says at its center: how to add its first node.

use crate::gui::ui_action::Ui;
use glam::Vec2;
use palantir::{Align, Configure, Panel, Size, Sizing, Text, WidgetId, fmt};
use scenarium::GraphId;

use crate::gui::command::Command;
use crate::gui::theme::Theme;
use crate::gui::widgets::support;

/// One muted line at the center of `graph`'s pane, `Shift+A or a double-click adds a node`. It
/// takes no input, so a double-click on it lands on the canvas it names.
pub(super) fn show(ui: &mut Ui, graph: GraphId, theme: &Theme, pane: Size) {
    let keys = Command::AddNode
        .keys()
        .expect("Add Node has a chord, which the reference names");
    let style = support::muted_text(ui, theme, theme.font.body);
    Panel::zstack()
        .id(wid(graph))
        .at(Vec2::ZERO)
        .size((Sizing::fixed(pane.w), Sizing::fixed(pane.h)))
        .child_align(Align::CENTER)
        .show(ui, |ui| {
            Text::new(fmt!(ui, "{keys} or a double-click adds a node"))
                .style(&style)
                .show(ui);
        });
}

pub(crate) fn wid(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.empty_hint", graph))
}
