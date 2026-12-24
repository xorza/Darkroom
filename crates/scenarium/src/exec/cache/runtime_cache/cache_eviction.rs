//! What an eviction let go.

use crate::exec::cache::runtime_cache::error::CacheNodeFailure;
use crate::identity::program_id::ProgramId;

/// What an eviction came to for each node it reached, in program order.
#[derive(Debug, Default)]
pub(crate) struct CacheEviction {
    /// The nodes that hold nothing any more, in RAM or on disk.
    pub(crate) evicted: Vec<ProgramId>,
    /// The nodes whose blob would not go, which keep their value.
    pub(crate) failures: Vec<CacheNodeFailure>,
}
