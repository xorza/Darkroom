//! [`PaneAsk`]: what a command asks of one graph pane.

use scenarium::NodeId;

use crate::gui::frame::view_framing::ViewFraming;

/// What a command asks of one graph pane, answered at its next input stage, where it has its
/// geometry, pointer and widget ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneAsk {
    Frame(ViewFraming),
    /// Open the palette at the pointer, or at the pane's center when the pointer is outside it.
    AddNode,
    /// Paste the clipboard's clip centered where [`Self::AddNode`] opens the palette.
    Paste,
    /// Open the palette to pick what takes the node's place.
    Replace(NodeId),
    /// Open the editor of the node's title.
    Rename(NodeId),
}
