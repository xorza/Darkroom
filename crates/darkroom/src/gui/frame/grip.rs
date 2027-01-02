//! [`Grip`]: what of the canvas a drag holds.

use palantir::PointerButton;
use scenarium::{EventPort, TriggerPort};

use crate::core::document::item_id::ItemId;
use crate::core::document::port_ref::PortRef;
use crate::core::document::tie::TieId;

/// What a drag on a graph pane went down on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    /// The canvas itself, with nothing over it, under this button.
    Canvas(PointerButton),
    /// A node by its body or its title, or a tie by its band.
    Item(ItemId),
    Port(PortRef),
    Event(EventPort),
    Trigger(TriggerPort),
    /// The knob that turns a tie.
    Knob(TieId),
    /// The zoom in the band over the canvas.
    Zoom,
}

impl Grip {
    /// The item whose widget holds the pointer.
    pub(crate) const fn item(self) -> Option<ItemId> {
        match self {
            Self::Item(item) => Some(item),
            Self::Port(port) => Some(ItemId::Node(port.node_id())),
            Self::Event(event) => Some(ItemId::Node(event.node_id)),
            Self::Trigger(trigger) => Some(ItemId::Node(trigger.node_id)),
            Self::Knob(tie) => Some(ItemId::Tie(tie)),
            Self::Canvas(_) | Self::Zoom => None,
        }
    }
}
