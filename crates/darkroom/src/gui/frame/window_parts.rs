//! [`WindowParts`]: what one record of the window takes past its stage.

use palantir::ImageHandle;

use crate::core::status_log::StatusLog;
use crate::gui::theme::Theme;

/// What a window's record takes past its stage: the notes that stand, the process's memory and what
/// its viewers wear.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WindowParts<'a> {
    pub(crate) status: &'a StatusLog,
    /// The bytes this process holds, from
    /// [`MemorySampler`](crate::gui::state::memory_sampler::MemorySampler); `0` before a reading.
    pub(crate) process_memory: u64,
    /// The dark scheme's theme, which what stands over a picture wears in both.
    pub(crate) over_picture: &'a Theme,
    /// The tile of the image viewers' checkerboard.
    pub(crate) checker: &'a ImageHandle,
}
