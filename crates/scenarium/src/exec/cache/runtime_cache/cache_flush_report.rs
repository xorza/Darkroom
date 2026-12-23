//! What a flush sweep did not leave on disk.

use crate::exec::cache::runtime_cache::error::{CacheFlushUnsupported, CacheNodeFailure};

/// What a flush sweep did *not* leave on disk. Split in two because the caller decides which half
/// to raise: a failure may pass on the next write, while an unsupported type never persists until
/// the library registers a codec for it.
///
/// Absent from both vectors is a node with nothing to write: not disk-backed, or holding no value
/// current under its digest.
#[derive(Debug, Default)]
pub(crate) struct CacheFlushReport {
    pub(crate) failures: Vec<CacheNodeFailure>,
    pub(crate) unsupported: Vec<CacheFlushUnsupported>,
}
