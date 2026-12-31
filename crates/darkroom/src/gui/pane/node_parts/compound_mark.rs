//! The mark of an instance's compound, on its card and in the inspector.

use palantir::WidgetId;

use crate::core::document::compound_side::ReadOnly;
use crate::core::document::navigation::Navigation;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;

/// An instance's compound mark, after its title: the glyph alone says
/// whether the compound takes edits (small graph), is locked by its author (padlock) or follows the
/// library (chain). A press opens the compound, as a double-click on the body does, as Blender's
/// group node enters its group from the icon in its header. The rest of the card stays a node's: a
/// lock guards what lies inside the compound, while the instance's wiring, constants and cache live
/// in the graph that holds it.
pub(crate) fn show(ui: &mut Ui, node: NodeCtx<'_>, wid: WidgetId) {
    let Some(compound) = node.compound() else {
        return;
    };
    let graph_ctx = node.graph_ctx;
    let (icon, tooltip) = compound_look(graph_ctx.document().sides[&compound].read_only());
    let theme = node.theme();
    let through = graph_ctx.through().map(|path| path.child(node.node_id));
    IconButton::press(icon, wid, theme.badge.kind, tooltip)
        .show(ui, theme)
        .on_click(ui, move |_| {
            UiAction::navigate(Navigation::Enter { compound, through })
        });
}

/// The glyph a compound's read-only state wears, on instance marks and in its pane's header.
pub(crate) const fn read_only_icon(why: ReadOnly) -> Icon {
    match why {
        ReadOnly::Locked => Icon::Lock,
        ReadOnly::Follows => Icon::Link,
    }
}

const fn compound_look(read_only: Option<ReadOnly>) -> (Icon, &'static str) {
    match read_only {
        None => (Icon::Compound, "Compound — open it"),
        Some(why @ ReadOnly::Locked) => (
            read_only_icon(why),
            "Locked compound — open it; Unlock from this node's menu or its pane",
        ),
        Some(why @ ReadOnly::Follows) => (
            read_only_icon(why),
            "Follows the library — open it; Make Local from this node's menu or its pane",
        ),
    }
}

#[cfg(test)]
mod tests {
    use crate::core::document::compound_side::ReadOnly;
    use crate::gui::pane::node_parts::compound_mark::compound_look;
    use crate::gui::widgets::icon::Icon;

    #[test]
    fn the_glyph_says_whether_the_compound_takes_edits() {
        let glyph = |read_only| compound_look(read_only).0;
        assert_eq!(glyph(None), Icon::Compound);
        assert_eq!(glyph(Some(ReadOnly::Locked)), Icon::Lock);
        assert_eq!(glyph(Some(ReadOnly::Follows)), Icon::Link);
    }
}
