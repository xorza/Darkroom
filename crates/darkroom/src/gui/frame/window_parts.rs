//! [`WindowParts`]: what one record of the window takes past its stage.

use palantir::ImageHandle;

use crate::core::io::preferences::Preferences;
use crate::core::status_log::StatusMessage;

/// What a window's record takes past its stage: the preferences its forms show, and the
/// status bar's inputs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WindowParts<'a> {
    pub(crate) preferences: &'a Preferences,
    pub(crate) status: StatusInputs<'a>,
    /// The tile of the image viewers' checkerboard.
    pub(crate) checker: &'a ImageHandle,
}

/// The status bar's inputs that `App` owns beside the run projection.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct StatusInputs<'a> {
    /// The engine's last failure or warning
    /// ([`StatusLog::cur`](crate::core::status_log::StatusLog::cur)), shown until a success of its
    /// family clears it.
    pub(crate) message: Option<StatusMessage<'a>>,
    /// The bytes this process holds, from
    /// [`MemorySampler`](crate::gui::state::memory_sampler::MemorySampler).
    pub(crate) process_memory: u64,
}
