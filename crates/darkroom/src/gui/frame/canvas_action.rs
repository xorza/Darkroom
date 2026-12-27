//! [`CanvasAction`]: what a row over a graph's canvas, or a command, asks of its pane.

use glam::Vec2;
use palantir::{EditEnd, Key};
use scenarium::NodeId;

use crate::core::document::item_id::ItemId;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::gui::frame::view_framing::ViewFraming;

/// What only the pane can do, as it holds its geometry and the state of its menus. An `at` is the
/// pointer's place in the window as the command came; with none, or one outside the canvas, the
/// canvas's center stands for it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CanvasAction {
    Frame(ViewFraming),
    /// Open the palette to add a node.
    AddNode {
        at: Option<Vec2>,
    },
    /// Open the palette to pick what takes the node's place.
    Replace {
        node_id: NodeId,
        at: Option<Vec2>,
    },
    /// Paste the clip `text` holds, centered.
    Paste {
        text: String,
        at: Option<Vec2>,
    },
    /// Open the editor of the node's title.
    Rename(NodeId),
    CloseMenu(CanvasMenu),
    /// Click a node or a tie, apart from where it stands.
    Click {
        item: ItemId,
        mode: ClickMode,
    },
    /// List what the new-node palette has for this query.
    Search(String),
    /// A key pressed while the palette is open: Up and Down move the row Enter picks.
    PaletteKey(Key),
    EndSearch(EditEnd),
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
