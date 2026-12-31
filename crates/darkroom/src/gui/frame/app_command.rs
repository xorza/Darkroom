//! [`AppCommand`]: what a surface asks of the shell. Data only: `App::run_command` does the work,
//! as it owns the document, runtime, preferences and dialogs they bridge.

use std::path::PathBuf;

use palantir::{Screenshot, ScreenshotError};
use scenarium::{CompoundId, GraphId, Node, NodeAddr, NodeId, ProgramId};

use crate::core::edit::const_target::ConstTarget;
use crate::core::io::preferences::ml_model_kind::MlModelKind;
use crate::core::io::preferences::preference_edit::PreferenceEdit;
use crate::core::runtime_host::run_ask::RunAsk;
use crate::core::status_log::StatusFamily;
use crate::gui::frame::dialog_choice::{DialogChoice, DialogTick};
use crate::gui::frame::sheet::Sheet;
use crate::gui::path_type::PathType;

/// What only the shell can do, run in `App::update`: each needs `&mut App`, a blocking dialog, or
/// both. Pane rearrangements use [`DockOperation`](palantir::DockOperation) instead.
#[derive(Debug)]
pub(crate) enum AppCommand {
    File(FileCommand),
    /// Open the document at this path, as a pick of a recent document asks.
    OpenAt(PathBuf),
    /// Pick a picture's file, in a blocking dialog, and add the node that loads it, shown in the
    /// viewer.
    OpenImage,
    Run(RunCommand),
    /// Show the image of one node in the viewer that follows, and run what it takes: in that order, as
    /// the program holds what the viewers show.
    Look(ProgramId),
    /// Pick a file for one of the ML nodes' models, in a blocking dialog.
    PickMlModel(MlModelKind),
    /// Look again at the file one of the ML nodes' models names.
    RecheckMlModel(MlModelKind),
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
    /// Answer the dialog that is up.
    Answer(DialogChoice),
    /// Set a checkbox of the dialog that is up.
    Tick(DialogTick),
    /// Pick a path for a constant, in a blocking dialog filtered by the pick's path type; what it
    /// answers lands as an ordinary undoable edit. Raised by a path editor's pick button.
    PickPath(PathPick),
    /// An image of the window, and the full-resolution image a viewer draws.
    View(ViewCommand),
    /// Open a page over the window in place of the one that is, or close it.
    Sheet(Option<Sheet>),
    /// As Ctrl+Z.
    Undo,
    /// As Ctrl+Shift+Z.
    Redo,
    /// Quit the app, through the unsaved-changes prompt.
    Quit,
    /// Go on with the open or the quit that waited for a file job, which ended by now.
    Land,
    /// Set one choice of the preferences.
    Prefer(PreferenceEdit),
    /// Open a web page in the browser.
    OpenUrl(&'static str),
    /// Close the note of this family.
    CloseNote(StatusFamily),
    /// Park a warning as a note: an edit the document's rules refused, or what an edit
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
    /// Stop the pack or the open that runs, which then changes nothing.
    CancelJob,
}

/// Where an image of the window goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CaptureTarget {
    Clipboard,
    /// A PNG file.
    Png(PathBuf),
}

/// What the window shows: an image of it as the frame paints it, and the full-resolution image a
/// viewer draws.
#[derive(Debug)]
pub(crate) enum ViewCommand {
    CopyImage,
    /// Prompt for a file and save the image there as a PNG.
    SaveImage,
    /// The image one of the two asked for, or why the window took no ask.
    Captured {
        target: CaptureTarget,
        shot: Result<Screenshot, ScreenshotError>,
    },
    /// Convert `program_id`'s stored image at full resolution, as [`PreviewStore::convert_full`]
    /// does: a viewer raises it for an image it found [`FullView::Unasked`].
    ///
    /// [`PreviewStore::convert_full`]: crate::gui::state::preview_store::PreviewStore::convert_full
    /// [`FullView::Unasked`]: crate::gui::state::preview_store::FullView::Unasked
    ConvertFull {
        program_id: ProgramId,
    },
}

/// Graph execution and the worker event loop. Commands only request work; worker status reports
/// drive the toolbar's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunCommand {
    Ask(RunAsk),
    /// Remove one authored node's compiled runtime-cache cone, in every instance of its graph,
    /// from RAM and disk.
    EvictCache(NodeAddr),
    /// Write one authored node's resident value, in every instance of its graph, to the disk
    /// store now; raised when its cache mode gains the disk bit.
    FlushCache(NodeAddr),
    Cancel,
    /// Stop the worker's event loop.
    StopEvents,
}

/// A click on a path editor's pick button: what to set and the path type that chooses the dialog
/// and its filter. The dialog blocks, so it runs in `App::update`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PathPick {
    pub(crate) target: ConstTarget,
    /// Taken from the port's type — the value carries only the selected path strings.
    pub(crate) path_type: PathType,
}
