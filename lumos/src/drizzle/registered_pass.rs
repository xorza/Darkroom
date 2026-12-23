//! [`RegisteredPass`]: the stack a drizzle of frames with their warps in hand is made after.

use crate::combine::stack_config::StackConfig;
use crate::registration::resample::warp_config::WarpConfig;

/// How the frames are warped and combined before they are drizzled. That stack gives each frame
/// its photometric scale and its weight, and is what its pixels are held to
/// ([`BlotRejection`](crate::BlotRejection)); a mosaic goes into it demosaiced.
#[derive(Debug, Clone)]
pub struct RegisteredPass {
    pub warp: WarpConfig,
    pub stack: StackConfig,
}

impl Default for RegisteredPass {
    fn default() -> Self {
        Self {
            warp: WarpConfig::default(),
            stack: StackConfig::light(),
        }
    }
}
