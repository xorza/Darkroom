//! [`CanvasAction`]: what a row over a graph's canvas, or a command, asks of its pane.

use glam::Vec2;
use palantir::{Click, ClipboardError, Drag, EditEnd, Key, PointerButton, ScrollInput, WidgetId};
use scenarium::{InputPort, NodeId, OutputPort};

use crate::core::document::item_id::ItemId;
use crate::core::document::tie::TieId;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::gui::frame::grip::Grip;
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
    /// Ask the clipboard for its text, which comes as [`Self::PasteText`].
    Paste {
        at: Option<Vec2>,
    },
    /// Paste the clip that `text` holds, what the clipboard gave, centered.
    PasteText {
        text: Result<Option<String>, ClipboardError>,
        at: Option<Vec2>,
    },
    /// Open the editor of the node's title.
    Rename(NodeId),
    /// A step of the drag that holds `grip`.
    Drag {
        grip: Grip,
        drag: Drag,
    },
    /// A wheel, a touchpad or a pinch over the canvas.
    Scroll(ScrollInput),
    Press(PressAction),
    Palette(PaletteAction),
}

/// What a press or a click on the canvas asks, which does nothing beside a held drag: a second
/// button starts nothing, as Pointer Events fire no second `pointerdown` for a chorded one
/// ([Pointer Events 3](https://www.w3.org/TR/pointerevents3/)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PressAction {
    Click {
        on: ClickTarget,
        button: PointerButton,
        click: Click,
    },
    /// Select a node or a tie, as a click on its title does.
    Select { item: ItemId, mode: ClickMode },
    /// Clear what an input holds, or give a bare one its default constant.
    ToggleBinding(InputPort),
    /// Clear each input that reads an output.
    ClearConsumers(OutputPort),
    /// Let a tie turn with its wires again.
    FreeAngle(TieId),
    /// Open the menu `menu` of a port with its corner at `at`.
    OpenPortMenu { menu: WidgetId, at: Vec2 },
}

/// What a person does in the open new-node palette.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PaletteAction {
    /// List what there is for this query.
    Search(String),
    /// Up and Down move the row Enter picks.
    Key(Key),
    /// The pointer moved, to here.
    Pointer(Vec2),
    /// List one category by its place at the left, or all of them.
    Category(Option<usize>),
    /// The typing in the search field ended.
    End(EditEnd),
    /// Pick the row listed at this place.
    Pick(usize),
}

/// What a click on the canvas landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickTarget {
    /// The canvas itself, with nothing over it.
    Canvas,
    /// A node's body or a tie's band.
    Item(ItemId),
}
