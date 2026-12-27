use glam::Vec2;
use palantir::{Configure, Menu, SizeSpec};
use scenarium::GraphId;

use crate::gui::frame::canvas_action::{CanvasAction, CanvasMenu};
use crate::gui::ui_action::{Ui, UiAction};

/// Shared open/close lifecycle and look for the canvas's anchored context popups. Owns only the
/// surface-space anchor and the dismiss bookkeeping; each caller stores its own per-open extras
/// (target node, drop position, …).
#[derive(Default, Debug)]
pub(crate) struct AnchoredMenu {
    /// The surface-space point the menu was raised at; palantir's popup keeps its first-frame
    /// place, so the palette does not move as a query shrinks its list.
    anchor: Option<Vec2>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PopupShape {
    pub(crate) menu: CanvasMenu,
    /// Caps the popup so a tall body scrolls (the new-node palette); `None` hugs the content.
    pub(crate) max_height: Option<f32>,
}

impl AnchoredMenu {
    pub(crate) const fn reset(&mut self) {
        self.anchor = None;
    }

    pub(crate) const fn open_at(&mut self, anchor: Vec2) {
        self.anchor = Some(anchor);
    }

    /// For a caller with per-frame setup to skip: [`Self::show`] skips a closed menu only after its
    /// arguments have been built.
    pub(crate) const fn is_open(&self) -> bool {
        self.anchor.is_some()
    }

    /// Shows the menu when open, recording `body` inside a palantir [`Menu`] shaped by `shape`. A
    /// pick, an Esc or an outside click closes it: `graph`'s pane then resets this, ahead of the
    /// record.
    pub(crate) fn show(
        &self,
        ui: &mut Ui,
        graph: GraphId,
        shape: PopupShape,
        body: impl FnOnce(&mut Ui),
    ) {
        let PopupShape { menu, max_height } = shape;
        let Some(anchor) = self.anchor else {
            return;
        };
        let mut shown = Menu::at(anchor)
            .id_salt(("canvas_menu", menu))
            .size(SizeSpec::HUG);
        if let Some(h) = max_height {
            shown = shown.max_size((f32::INFINITY, h));
        }
        shown.show(ui, body).response.on_close(ui, move |_| {
            let action = CanvasAction::CloseMenu(menu);
            UiAction::Canvas { graph, action }
        });
    }
}
