//! What one run reports: live progress through
//! [`RunReporter`](run_reporter::RunReporter) while it runs, and the
//! [`ExecOutcome`](exec_outcome::ExecOutcome) it hands back.
//!
//! [`NodeStatus`](node_status::NodeStatus) is both the row the executor emits and the row the host
//! consumes, which [`RunSummary`](crate::worker::run_summary::RunSummary) publishes verbatim. A
//! node appears at most once, so no consumer's fold order can change its result.

pub(crate) mod armed_event;
pub(crate) mod exec_outcome;
pub(crate) mod node_status;
pub(crate) mod run_reporter;
