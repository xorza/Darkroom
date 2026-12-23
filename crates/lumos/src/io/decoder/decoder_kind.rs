//! [`DecoderKind`]: which decoder a frame's planes came from.

use serde::{Deserialize, Serialize};

/// Which decoder produced a cached frame's planes. A RAW frame decodes to a demosaiced image or an
/// undemosaiced sensor plane of the same size, so the key needs this to tell them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DecoderKind {
    /// [`LoadCtx::linear`](crate::LoadCtx::linear).
    Linear,
    /// [`LoadCtx::cfa`](crate::LoadCtx::cfa).
    Cfa,
}
