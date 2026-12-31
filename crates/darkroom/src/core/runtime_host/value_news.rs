//! [`ValueNews`]: what the worker's word means for the pictures shown.

use scenarium::{DynamicValue, ProgramId};

/// What one frame's reports and publishes do to the values shown, in the ids of the nodes they are
/// shown for: a tap's is its node's. Applied in the order of the fields: a run error and an
/// eviction came ahead of every value still here, as the
/// [`WorkerOutbox`](crate::core::worker_outbox::WorkerOutbox) drops those they take.
#[derive(Debug, Default)]
pub(crate) struct ValueNews {
    /// Every picture goes, as a run failed.
    pub(crate) cleared: bool,
    pub(crate) evicted: Vec<ProgramId>,
    pub(crate) published: Vec<(ProgramId, DynamicValue)>,
}
