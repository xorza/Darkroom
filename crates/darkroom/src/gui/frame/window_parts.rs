//! [`WindowParts`]: what one record of the window takes past its stage.

use palantir::ImageHandle;

use crate::core::io::preferences::Preferences;
use crate::core::status_log::StatusLog;

/// What a window's record takes past its stage: the preferences its forms show, the
/// notes that stand and the process's memory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WindowParts<'a> {
    pub(crate) preferences: &'a Preferences,
    pub(crate) status: &'a StatusLog,
    /// The bytes this process holds, from
    /// [`MemorySampler`](crate::gui::state::memory_sampler::MemorySampler); `0` before a reading.
    pub(crate) process_memory: u64,
    /// The tile of the image viewers' checkerboard.
    pub(crate) checker: &'a ImageHandle,
}
