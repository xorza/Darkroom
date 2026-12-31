//! [`RunAsk`]: what a person asks the runtime to run.

use scenarium::ProgramId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunAsk {
    /// Every sink, and what the viewers show.
    Sinks,
    /// What a viewer shows of one node. In On Change the refresh gives it, as it keeps every card
    /// and viewer current; in Manual the node runs alone.
    View(ProgramId),
    /// One program node's upstream cone, its outputs delivered ("run to this node").
    Node(ProgramId),
    /// The event loop: emitter events run their subscribers.
    EventLoop,
}
