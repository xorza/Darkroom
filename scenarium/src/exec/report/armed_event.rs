//! [`ArmedEvent`]: an event source a successful run armed.

use crate::decl::func::event_lambda::EventLambda;
use crate::exec::program_event::ProgramEvent;
use crate::runtime::shared_any_state::SharedAnyState;

/// One `(event, lambda, state)` triple a successful event-source run armed, spawned by the worker
/// as a looping task. Carried on
/// [`ExecOutcome::armed_events`](crate::exec::report::exec_outcome::ExecOutcome::armed_events).
#[derive(Debug)]
pub(crate) struct ArmedEvent {
    pub(crate) event: ProgramEvent,
    pub(crate) lambda: EventLambda,
    pub(crate) state: SharedAnyState,
}
