use glam::Vec2;
use palantir::{Configure, Menu, SizeSpec, Ui};

/// Shared open/close lifecycle and look for the canvas's anchored context popups (the node menu
/// and the new-node palette). Owns only the surface-space anchor and the dismiss bookkeeping; each
/// caller stores its own per-open extras (target node, drop position, …).
#[derive(Default, Debug)]
pub(crate) struct AnchoredMenu {
    /// The surface-space point the menu was raised at; palantir's popup keeps its first-frame
    /// place, so the palette does not move as a query shrinks its list.
    anchor: Option<Vec2>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PopupShape {
    pub(crate) id_salt: &'static str,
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

    /// For a caller with per-frame setup to skip: [`Self::show`] answers `None` for a closed menu
    /// only after its arguments have been built.
    pub(crate) const fn is_open(&self) -> bool {
        self.anchor.is_some()
    }

    /// Shows the menu when open, recording `body` inside a palantir [`Menu`] shaped by `shape`.
    /// `body` returns the pick, if any; a pick, an Esc or an outside click closes the menu.
    pub(crate) fn show<T>(
        &mut self,
        ui: &mut Ui,
        shape: PopupShape,
        body: impl FnOnce(&mut Ui) -> Option<T>,
    ) -> Option<T> {
        let PopupShape {
            id_salt,
            max_height,
        } = shape;
        let anchor = self.anchor?;
        let mut pick = None;
        let mut menu = Menu::at(anchor).id_salt(id_salt).size(SizeSpec::HUG);
        if let Some(h) = max_height {
            menu = menu.max_size((f32::INFINITY, h));
        }
        let closed = menu
            .show(ui, |ui| {
                pick = body(ui);
            })
            .closed();
        // A pick closes the menu through its row or `Ui::close_overlay`, so its input goes back
        // with it.
        debug_assert!(pick.is_none() || closed, "a pick closes the menu");
        if closed {
            self.anchor = None;
        }
        pick
    }
}
