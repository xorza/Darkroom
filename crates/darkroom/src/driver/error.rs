//! Why a driver call failed, each case with what an agent needs to correct the call.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use glam::UVec2;
use palantir::{GpuRequestError, LocateError, PlayError};

use crate::driver::CopyLimit;
use crate::gui::app::error::DrivenOpenError;

/// A driver call that could not do what it was asked.
#[expect(
    clippy::module_name_repetitions,
    reason = "an error carries its domain's name, as `ExecError` does"
)]
#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    /// A locator that names no one place, with palantir's hint, and the canvas's for a place
    /// out of view. The variant restates the error, which is not a cause under it.
    #[error("{}", locate_message(.0))]
    Locate(LocateError),
    #[error("the editor quit, as an action asked (File ▸ Quit or Ctrl+Q), and the session ended")]
    Quit,
    #[error("the editor still asked for frames {frames_recorded} frames after {step}")]
    Unsettled { step: String, frames_recorded: u32 },
    #[error("the editor did not settle within {} s after {step}", .waited.as_secs_f32())]
    UnsettledInTime { step: String, waited: Duration },
    #[error("{region} covers none of the window; pick a region inside it")]
    EmptyRegion { region: String },
    /// A failure of palantir's player the editor has no words of its own for, in palantir's.
    #[error(transparent)]
    Played(PlayError),
    #[error("this session paints with no GPU: start it with the GPU display")]
    NoGpu,
    #[error(
        "a window of {}x{} is past this GPU's {limit} pixels a side; ask for a smaller one",
        .size.x,
        .size.y
    )]
    WindowTooLarge { size: UVec2, limit: u32 },
    #[error("the GPU device was lost before the picture came back; take the shot again")]
    DeviceLost,
    #[error("the GPU did not finish the frame in time and hangs; the shot has no pixels")]
    GpuTimedOut,
    #[error("no run ended within {seconds} s; darkroom_state says what runs")]
    RunTimeout { seconds: f32 },
    #[error("no run was started since the last wait; start one in a darkroom_act, as with ctrl+r")]
    NoRun,
    #[error("the caller no longer waits for the run")]
    GivenUp,
    #[error(
        "{found:?} is a control character no key types; type a newline or a tab, or press the key"
    )]
    Untypable { found: char },
    #[error("a drag of {travel} px is too short to start a drag and would click; drag farther")]
    ShortDrag { travel: f32 },
    #[error(
        "the project folder {} is over the copy limit of {} MiB or {} files and folders; open it \
         in place instead",
        .folder.display(),
        .limit.bytes / (1024 * 1024),
        .limit.entries
    )]
    FolderTooLarge { folder: PathBuf, limit: CopyLimit },
    #[error(
        "{} links to a folder, which a copy cannot follow safely; open the project in place",
        .path.display()
    )]
    LinkedFolder { path: PathBuf },
    #[error(
        "{} holds paths that climb out of its folder ({}), which a copy of the folder alone would \
         point at other files; open it in place",
        .document.display(),
        .paths.join(", ")
    )]
    PathsLeaveFolder {
        document: PathBuf,
        paths: Vec<String>,
    },
    #[error(
        "the editor did not open {}: {}",
        .path.display(),
        .status.as_deref().unwrap_or("it said nothing")
    )]
    NotOpened {
        path: PathBuf,
        /// The editor's status line after the open, which names why: the load's error, as the
        /// editor reports it to a person.
        status: Option<String>,
    },
    #[error(
        "{} has unsaved edits, which an open would discard; save them or undo them first",
        .document
            .as_ref()
            .map_or_else(|| "the new document".into(), |path| path.display().to_string())
    )]
    Unsaved { document: Option<PathBuf> },
    #[error(
        "the editor waits on a native file dialog, which only the person at the window answers"
    )]
    NativeDialog,
    #[error(
        "the window is minimized or hidden, and runs no frame until it is shown; ask the person to \
         show it"
    )]
    WindowHidden,
    #[error(
        "the window ran no frame within {} s; its thread is busy, or hangs",
        .waited.as_secs_f32()
    )]
    NoFrame { waited: Duration },
    #[error("the window closed, and the session with it: the person at it closed it, or it quit")]
    WindowClosed,
    #[error("the GPU display needs an adapter, and none is usable")]
    NoAdapter(#[from] GpuRequestError),
    #[error("{} has no parent folder to copy", .path.display())]
    NoFolder { path: PathBuf },
    #[error("{}", .path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// A [`Driver::act`](crate::driver::Driver::act) that stopped at `error`, after the first `ran`
/// actions played: `ran` is the failing action's index, or the batch's length when every action
/// played and reading the editor after them failed.
#[derive(Debug, thiserror::Error)]
#[error("after {ran} actions")]
pub struct ActFailure {
    pub ran: usize,
    #[source]
    pub error: DriverError,
}

impl From<LocateError> for DriverError {
    fn from(error: LocateError) -> Self {
        Self::Locate(error)
    }
}

impl From<DrivenOpenError> for DriverError {
    fn from(error: DrivenOpenError) -> Self {
        match error {
            DrivenOpenError::Unsaved { document } => Self::Unsaved { document },
            DrivenOpenError::NotOpened { path, status } => Self::NotOpened { path, status },
        }
    }
}

impl DriverError {
    /// Whether a settle with a limit settled: one still busy at the limit did not, and any other
    /// failure is [`Self::played`]'s.
    pub(crate) fn settled(step: &str, settled: Result<u32, PlayError>) -> Result<bool, Self> {
        match settled {
            Ok(_) => Ok(true),
            Err(PlayError::StillBusy { .. }) => Ok(false),
            Err(error) => Err(Self::played(step, error)),
        }
    }

    /// What `error` of palantir's player means to the editor's driver, each case kept with the
    /// driver's own hint, and a failed settle named after `step`, what the driver played.
    pub(crate) fn played(step: &str, error: PlayError) -> Self {
        match error {
            PlayError::Locate(error) => Self::Locate(error),
            PlayError::Unsettled { frames_recorded } => Self::Unsettled {
                step: step.to_string(),
                frames_recorded,
            },
            PlayError::Untypable { found } => Self::Untypable { found },
            PlayError::ShortDrag { travel } => Self::ShortDrag { travel },
            PlayError::EmptyRegion => Self::EmptyRegion {
                region: "the region".to_string(),
            },
            PlayError::NoPixels | PlayError::NoDevice => Self::NoGpu,
            PlayError::DeviceLost => Self::DeviceLost,
            PlayError::GpuTimedOut => Self::GpuTimedOut,
            PlayError::Disconnected => Self::WindowClosed,
            PlayError::Blocked => Self::NativeDialog,
            PlayError::Hidden => Self::WindowHidden,
            PlayError::NoFrame { waited } => Self::NoFrame { waited },
            PlayError::Busy { waited } | PlayError::StillBusy { waited } => Self::UnsettledInTime {
                step: step.to_string(),
                waited,
            },
            other => Self::Played(other),
        }
    }
}

/// palantir's message for `error`, and for a place out of view the canvas's way to it.
fn locate_message(error: &LocateError) -> String {
    match error {
        LocateError::OffScreen { locator } => format!(
            "{locator} is in the document but not on screen; pan or zoom the canvas to it, or \
             scroll its panel"
        ),
        error => error.to_string(),
    }
}
