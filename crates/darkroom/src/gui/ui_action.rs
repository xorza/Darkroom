//! [`UiAction`]: what a row of the editor's records gives, and the [`Ui`] that names it.

use glam::Vec2;
use palantir::WidgetId;
use scenarium::{CompoundId, GraphId, OutputPort};

use crate::core::document::view_target::ViewTarget;
use crate::core::document::viewport::Viewport;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::port_edit::PortEdit;
use crate::gui::command::Command;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::library_action::LibraryAction;

pub(crate) type Ui = palantir::Ui<UiAction>;

/// What a person asked for on a widget, as its row spells it. Data only, for `App::update`, which
/// takes the frame's in the order they came, ahead of its record. One names what it acts on by id:
/// the document may have moved since the frame its row was recorded in, so what no longer holds
/// does nothing.
#[derive(Debug)]
pub(crate) enum UiAction {
    /// Raise a command against the active graph: its chord, or its row in the menu bar.
    Command(Command),
    /// Raise a command against `graph`: a chip of its pane, or a row of a menu there.
    PaneCommand {
        graph: GraphId,
        command: Command,
    },
    App(AppCommand),
    /// An edit or a navigation the widget spells whole.
    Document(DocumentRequest),
    /// Add an event to a compound's interface, under a fresh id.
    AddEvent(CompoundId),
    /// Put a preview wired to `output`, its corner at `pos`.
    AddPreview {
        graph: GraphId,
        output: OutputPort,
        pos: Vec2,
    },
    /// One change of a compound's interface.
    Interface {
        compound: CompoundId,
        edit: PortEdit,
    },
    Library {
        compound: CompoundId,
        action: LibraryAction,
    },
    /// Ask `graph`'s pane.
    Canvas {
        graph: GraphId,
        action: CanvasAction,
    },
    /// Open the menu `menu` of a port with its corner at `at`.
    OpenPortMenu {
        menu: WidgetId,
        at: Vec2,
    },
    /// Edit a compound's name in the chip of its tab.
    RenameTab(CompoundId),
    /// Frame `target`'s image by `view`; `None` fits it to the pane.
    FrameImage {
        target: ViewTarget,
        view: Option<Viewport>,
    },
}

impl UiAction {
    /// An edit of `graph`.
    pub(crate) const fn edit(graph: GraphId, intent: GraphIntent) -> Self {
        Self::Document(DocumentRequest::edit(graph, intent))
    }

    /// Whether the action leaves an open edit alone, as [`Command::keeps_edit`] says of a command.
    pub(crate) const fn keeps_edit(&self) -> bool {
        match self {
            Self::Command(command) | Self::PaneCommand { command, .. } => command.keeps_edit(),
            // An image lands a frame or more after its command, and reads no value.
            Self::App(AppCommand::View(_)) | Self::FrameImage { .. } => true,
            // A menu closes or opens over the document as it stands, and the field open as a node is
            // picked is the palette's own, whose text the document does not hold.
            Self::Canvas { .. } | Self::OpenPortMenu { .. } => true,
            Self::App(_)
            | Self::Document(_)
            | Self::AddEvent(_)
            | Self::AddPreview { .. }
            | Self::RenameTab(_)
            | Self::Interface { .. }
            | Self::Library { .. } => false,
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use glam::UVec2;

    use crate::gui::ui_action::UiAction;

    /// A test's window, whose rows give the editor's action.
    pub(crate) type Harness = palantir::Harness<UiAction>;

    /// A window of `size` that shapes real text.
    pub(crate) fn harness(size: UVec2) -> Harness {
        palantir::Harness::builder(size).actions().build()
    }

    /// [`harness`] with mono metrics.
    pub(crate) fn mono_harness(size: UVec2) -> Harness {
        palantir::Harness::builder(size).actions().mono().build()
    }
}
