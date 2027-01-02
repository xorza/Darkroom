//! [`UiAction`]: what a row of the editor's records gives, and the [`Ui`] that names it.

use glam::Vec2;
use palantir::Modifiers;
use scenarium::{CompoundId, ConstValue, GraphId, OutputPort};

use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::edit::const_target::ConstTarget;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::port_edit::{InterfaceSide, PortEdit};
use crate::gui::command::Command;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::dialog_choice::DialogTick;
use crate::gui::frame::library_action::LibraryAction;
use crate::gui::frame::viewer_action::ViewerAction;

pub(crate) type Ui = palantir::Ui<UiAction>;

/// What a person asked for on a widget, as its row spells it. Data only, for `App::update`, which
/// takes the frame's in the order they came, ahead of its record. One names what it acts on by id:
/// the document may have moved since the frame its row was recorded in, so what no longer holds
/// does nothing.
#[derive(Debug)]
pub(crate) enum UiAction {
    /// Raise a command against the active graph: its chord, `at` the pointer's place, or its row in
    /// the menu bar, whose place says nothing of the canvas.
    Command {
        command: Command,
        at: Option<Vec2>,
    },
    /// Raise a command against `graph`, `at` the pointer's place: a chip of its pane, or a row of a
    /// menu there.
    PaneCommand {
        graph: GraphId,
        command: Command,
        at: Vec2,
    },
    App(AppCommand),
    /// Set a checkbox of the dialog that is up.
    Tick(DialogTick),
    /// An edit or a navigation the widget spells whole.
    Document(DocumentRequest),
    /// Add a port to a side of a compound's interface, under a fresh id.
    AddPort {
        compound: CompoundId,
        side: InterfaceSide,
    },
    /// Put a preview wired to `output`, its corner at `pos`.
    AddPreview {
        graph: GraphId,
        output: OutputPort,
        pos: Vec2,
    },
    /// Make `value` the constant `target`.
    SetConst {
        target: ConstTarget,
        value: ConstValue,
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
    /// Esc, under these modifiers: what is held on a canvas goes back, else a plain one clears the
    /// active graph's selection.
    Escape(Modifiers),
    /// Edit a compound's name in the chip of its tab.
    RenameTab(CompoundId),
    /// Hold the viewer or the inspector that follows on its node, as this pinned tab.
    Pin(TabRef),
    /// Have this pinned tab follow again.
    Unpin(TabRef),
    /// Ask the viewer in `target`'s tab.
    Viewer {
        target: ViewTarget,
        action: ViewerAction,
    },
}

impl UiAction {
    /// An edit of `graph`.
    pub(crate) const fn edit(graph: GraphId, intent: GraphIntent) -> Self {
        Self::Document(DocumentRequest::edit(graph, intent))
    }

    pub(crate) const fn navigate(to: Navigation) -> Self {
        Self::Document(DocumentRequest::Navigate(to))
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use glam::UVec2;
    use palantir::TextShaper;

    use crate::gui::ui_action::UiAction;

    /// A test's window, whose rows give the editor's action.
    pub(crate) type Harness = palantir::Harness<UiAction>;

    /// A window of `size` that shapes real text.
    pub(crate) fn harness(size: UVec2) -> Harness {
        palantir::Harness::builder(size).actions().build()
    }

    /// [`harness`] with mono metrics.
    pub(crate) fn mono_harness(size: UVec2) -> Harness {
        palantir::Harness::builder(size)
            .actions()
            .shaper(TextShaper::mono())
            .build()
    }
}
