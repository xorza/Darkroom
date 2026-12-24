//! [`AppCommand`]: what a surface asks of the shell. Data only: `App::run_command` does the work,
//! as it owns the document, runtime, preferences and dialogs they bridge.

use std::num::NonZeroU32;
use std::path::PathBuf;

use lens::MlModelPaths;
use scenarium::{CompoundId, GraphId, InputPort, Node, NodeAddr, NodeId, PortId, ProgramId};

use crate::core::io::preferences::run_mode::RunMode;
use crate::gui::frame::pane_ask::PaneAsk;
use crate::gui::path_type::PathType;

/// A UI command deferred until after the pass that raises it: each needs `&mut App`, a blocking
/// dialog, or both. Pane rearrangements use [`DockOperation`](palantir::DockOperation) instead.
#[derive(Clone, Debug)]
pub(crate) enum AppCommand {
    File(FileCommand),
    /// Open the document at this path, as a pick of a recent document asks.
    OpenAt(PathBuf),
    Run(RunCommand),
    /// Pick a file for one of the ML nodes' models, in a blocking dialog.
    PickMlModel(MlModelKind),
    /// Pick the library folder, in a blocking dialog.
    PickLibraryFolder,
    /// Write compound `compound`'s definition, and those it places, into the library file that
    /// holds it, the file written whole.
    Publish {
        compound: CompoundId,
    },
    /// Raise the export dialog for compound `compound`.
    Export {
        compound: CompoundId,
    },
    /// Raise the Replace dialog for putting `with` in place of node `node_id` of `graph`.
    ProposeReplace {
        graph: GraphId,
        node_id: NodeId,
        with: Box<Node>,
    },
    /// Node edits raised via a dialog.
    Edit(EditCommand),
    /// An image of the window, and the full-resolution image a viewer draws.
    View(ViewCommand),
    /// Hand `ask` to `graph`'s pane, which answers it at its next pass. It names its graph, so a
    /// pane's chip asks its own pane and a menu the active one; the active graph read when the
    /// command runs is whichever pane last took an edit.
    Pane {
        graph: GraphId,
        ask: PaneAsk,
    },
    /// As Ctrl+Z.
    Undo,
    /// As Ctrl+Shift+Z.
    Redo,
    /// Quit the app, through the unsaved-changes prompt.
    Quit,
    /// Set when a run starts unasked.
    SetRunMode(RunMode),
    /// Park a warning on the status bar: an edit the document's rules refused, or what an edit
    /// dropped, its causes included.
    Warn(String),
}

/// Document file lifecycle: new / open / save / save-as, plain or zipped.
#[derive(Clone, Copy, Debug)]
pub(crate) enum FileCommand {
    New,
    Open,
    /// Save to the current file in the format its extension names, or prompt if there is none.
    Save,
    /// Always prompt, and write in the format the file type names: RON text, or the text zipped.
    SaveAs,
    /// Copy each file the document reads into its resources folder and point the paths there.
    PackResources,
    /// Stop the pack that runs, which then changes nothing.
    CancelPack,
}

/// What the window shows: an image of it as the next frame paints it, and the full-resolution
/// image a viewer draws.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ViewCommand {
    CopyImage,
    /// Prompt for a file and save the image there as a PNG.
    SaveImage,
    /// Convert `program_id`'s stored image at full resolution, its longest edge capped to
    /// `max_dim`, as [`PreviewStore::convert_full`] does: a viewer raises it for an image it
    /// found [`FullView::Unasked`].
    ///
    /// [`PreviewStore::convert_full`]: crate::gui::state::preview_store::PreviewStore::convert_full
    /// [`FullView::Unasked`]: crate::gui::state::preview_store::FullView::Unasked
    ConvertFull {
        program_id: ProgramId,
        max_dim: Option<NonZeroU32>,
    },
}

/// Graph execution and the worker event loop. Commands only request work; worker status reports
/// drive the toolbar's state.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RunCommand {
    Once,
    /// Evaluate the upstream cone of every preview that is not disabled, as Run on Change does.
    Previews,
    /// Evaluate one program node's upstream cone and deliver its outputs.
    Node(ProgramId),
    /// Remove one authored node's compiled runtime-cache cone, in every instance of its graph,
    /// from RAM and disk.
    EvictCache(NodeAddr),
    /// Write one authored node's resident value, in every instance of its graph, to the disk
    /// store now; raised when its cache mode gains the disk bit.
    FlushCache(NodeAddr),
    Cancel,
    /// Start the worker's event loop (emitter events → run subscribers).
    StartEvents,
    StopEvents,
}

/// Which of the ML nodes' model files a Browse pick sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MlModelKind {
    Denoise,
    StarRemoval,
}

impl MlModelKind {
    pub(crate) const fn path_mut(self, paths: &mut MlModelPaths) -> &mut Option<PathBuf> {
        match self {
            Self::Denoise => &mut paths.denoise,
            Self::StarRemoval => &mut paths.star_removal,
        }
    }
}

/// Edits that need a blocking dialog first; what it answers lands as an ordinary undoable edit.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EditCommand {
    /// Open a file dialog, filtered by the pick's path type. Raised by the pick button of a path's
    /// inline editor.
    PickPath(PathPick),
}

/// A click on a path editor's pick button: what to set and the path type that chooses the dialog
/// and its filter. The dialog can only run once the record pass is over.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PathPick {
    pub(crate) target: PathPickTarget,
    /// Taken from the port's type — the value carries only the selected path strings.
    pub(crate) path_type: PathType,
}

/// Which constant a picked path becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathPickTarget {
    Input { graph: GraphId, port: InputPort },
    InterfaceDefault { compound: CompoundId, port: PortId },
}
