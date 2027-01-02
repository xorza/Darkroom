//! [`ValueNews`]: what the worker's word means for the pictures shown.

use scenarium::{DynamicValue, ProgramId};

/// What one frame's reports and publishes do to the values shown, in the ids of the nodes they are
/// shown for: a tap's is its node's. Applied in the order of the fields: an eviction came ahead of
/// every value still here, as the [`WorkerOutbox`](crate::core::worker_outbox::WorkerOutbox) drops
/// those it takes.
#[derive(Debug, Default)]
pub(crate) struct ValueNews {
    pub(crate) evicted: Vec<ProgramId>,
    pub(crate) published: Vec<(ProgramId, DynamicValue)>,
    /// What a program that went published, which shows nowhere and is left to free.
    pub(crate) unshown: Vec<DynamicValue>,
}
