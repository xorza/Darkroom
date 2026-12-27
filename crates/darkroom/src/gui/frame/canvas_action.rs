//! [`CanvasAction`]: what a row over a graph's canvas asks of its pane.

/// What only the pane can do, as it holds the state of its menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CanvasAction {
    CloseMenu(CanvasMenu),
    /// Pick the row the new-node palette lists at this place.
    PickNode(usize),
}

/// A menu the canvas opens at the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CanvasMenu {
    /// The new-node palette.
    Palette,
    Node,
    Tie,
}
