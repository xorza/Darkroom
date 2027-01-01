//! [`Navigation`]: one move of what the window shows of the document.

use lens::DisplayStretch;
use palantir::DockOperation;
use scenarium::{CompoundId, GraphId, InstancePath, ProgramId};

use crate::core::document::tab_ref::TabRef;
use crate::core::document::viewport::Viewport;

/// What [`Document::navigate`](crate::core::document::Document::navigate) does. It is saved with the
/// document, records no undo step and leaves a clean document clean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Navigation {
    /// Put `graph`'s camera at `to`, a valid one: `crates/darkroom/AGENTS.md`, "Undo", "The camera
    /// is outside the undo history".
    SetViewport { graph: GraphId, to: Viewport },
    /// Change the pane arrangement.
    Arrange(DockOperation<TabRef>),
    /// Show `compound`'s pane through the instance `through`, and make it the active graph.
    Enter {
        compound: CompoundId,
        through: Option<InstancePath>,
    },
    /// Bring a tab into view, in its home where it is not open.
    Show(TabRef),
    /// Turn the open viewer or inspector that follows into this pinned tab, where it stands.
    Pin(TabRef),
    /// Turn this pinned tab back into the one that follows, where it stands.
    Unpin(TabRef),
    /// Show a node in the viewer held on it, else in the one that follows.
    ViewNode(ProgramId),
    /// Give one tab the whole window, or give the window back to the panes.
    Fill(Option<TabRef>),
    /// Have the viewers show a node with no Display of its own through `stretch`.
    StretchView {
        program_id: ProgramId,
        stretch: DisplayStretch,
    },
}
