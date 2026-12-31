//! [`WorkerOutbox`]: all the worker says that the next frame has not taken, in one order.

use std::collections::{HashMap, VecDeque};
use std::mem;
use std::sync::Mutex;

use common::MutexExt;
use scenarium::{DynamicValue, ProgramId, RunPhase, WorkerError, WorkerReport};

/// The worker's reports and the values its preview nodes published since the last drain, under one
/// lock, so a drain takes both at one moment: a value never comes ahead of the program that made it,
/// and one the worker let go never comes at all.
///
/// The values are a map by the publishing program node, not a queue: a preview shows the current
/// value, so latest-wins bounds them at one a preview however fast runs arrive, which matters for
/// full-resolution images. A preview in a compound is one program node per instance.
///
/// Each report is merged as it is posted: a report the
/// [fold](crate::core::worker_record::WorkerRecord) would overwrite before a frame shows it goes. A
/// hidden window drains nothing, so a queue that kept each report would grow for as long as an event
/// loop runs. This one holds, back to the last structural report, at most one `Activity`, one
/// `Completed`, one run error, one `Fence` and the progress of the run after them, of each node's
/// steps the last; a structural report answers a command or ends the event loop, so the commands
/// bound their count. Refused: pausing the event loops while the window is
/// hidden, as a browser stops `requestAnimationFrame`, which would stop a Watch Directory too; a
/// `WorkerRecord` shared with the worker thread.
///
/// What a report logs is logged before it is posted ([`WorkerBridge`]), so a merge loses no log
/// line.
///
/// [`WorkerBridge`]: crate::core::worker_bridge::WorkerBridge
#[derive(Debug, Default)]
pub(crate) struct WorkerOutbox {
    pending: Mutex<Drained>,
}

/// What one drain took: the reports in the order posted, and the last value each preview published.
#[derive(Debug, Default)]
pub(crate) struct Drained {
    pub(crate) reports: VecDeque<WorkerReport>,
    pub(crate) published: HashMap<ProgramId, DynamicValue>,
}

impl WorkerOutbox {
    /// Add `report`, after removing what it supersedes since the last structural report. A clear, a
    /// run error and an eviction take the values whose pictures they take, so a value drained with
    /// one shows no more than a value drained ahead of it.
    pub(crate) fn post(&self, report: WorkerReport) {
        let mut released: Vec<DynamicValue> = Vec::new();
        let mut guard = self.pending.lock_unpoisoned();
        let pending = &mut *guard;
        match &report {
            WorkerReport::Cleared(_) | WorkerReport::Error(WorkerError::Exec { .. }) => {
                released.extend(pending.published.drain().map(|(_, value)| value));
            }
            WorkerReport::Evicted { program_ids, .. } => {
                let evicted = program_ids.iter();
                released.extend(evicted.filter_map(|id| pending.published.remove(id)));
            }
            _ => {}
        }
        let since = pending
            .reports
            .iter()
            .rposition(is_structural)
            .map_or(0, |at| at + 1);
        let mut at = 0;
        pending.reports.retain(|held| {
            let superseded = at >= since && supersedes(&report, held);
            at += 1;
            !superseded
        });
        pending.reports.push_back(report);
        // The values may be hundreds of megabytes, freed once the frame can drain again.
        drop(guard);
        drop(released);
    }

    /// Publish `value` as preview node `program_id`'s current one, dropping the one before it.
    pub(crate) fn publish(&self, program_id: ProgramId, value: DynamicValue) {
        // The guard goes with this statement, the value before it after.
        let replaced = self
            .pending
            .lock_unpoisoned()
            .published
            .insert(program_id, value);
        drop(replaced);
    }

    /// Swap all since the last drain into the empty `into`. The buffers trade places, so a drain
    /// allocates nothing.
    pub(crate) fn drain(&self, into: &mut Drained) {
        debug_assert!(into.reports.is_empty(), "the last drain was folded whole");
        debug_assert!(into.published.is_empty(), "the last values were taken");
        mem::swap(into, &mut *self.pending.lock_unpoisoned());
    }
}

/// A report no later one supersedes across: a program installed or cleared, an eviction, the
/// worker's end, or a worker error that ends no run.
const fn is_structural(report: &WorkerReport) -> bool {
    match report {
        WorkerReport::Installed { .. }
        | WorkerReport::Cleared(_)
        | WorkerReport::Evicted { .. }
        | WorkerReport::Ended => true,
        WorkerReport::Error(error) => !matches!(error, WorkerError::Exec { .. }),
        WorkerReport::Activity(_)
        | WorkerReport::Progress { .. }
        | WorkerReport::Completed(_)
        | WorkerReport::Fence(_) => false,
    }
}

/// Whether folding `new` after `old` leaves what folding `new` alone leaves: an `Activity` overwrites the activity; a `Completed` replaces every node's results, and with
/// them every `Progress`, the activity, and the summary and RAM of an earlier one; a run error
/// clears the nodes, so a `Progress` and an earlier run error with them; a step replaces the step
/// before it of the same node; a fence answers for each before it. Refused: a `Completed`
/// over a run error, which clears the previews a `Completed` keeps, and the other way round, as a
/// run error keeps the RAM and activity a `Completed` sets.
fn supersedes(new: &WorkerReport, old: &WorkerReport) -> bool {
    match new {
        WorkerReport::Activity(_) => matches!(old, WorkerReport::Activity(_)),
        WorkerReport::Fence(_) => matches!(old, WorkerReport::Fence(_)),
        WorkerReport::Completed(_) => matches!(
            old,
            WorkerReport::Completed(_) | WorkerReport::Progress { .. } | WorkerReport::Activity(_)
        ),
        WorkerReport::Error(WorkerError::Exec { .. }) => matches!(
            old,
            WorkerReport::Error(WorkerError::Exec { .. }) | WorkerReport::Progress { .. }
        ),
        WorkerReport::Progress {
            program_id,
            phase: RunPhase::Working(_),
        } => matches!(
            old,
            WorkerReport::Progress { program_id: held, phase: RunPhase::Working(_) }
                if held == program_id
        ),
        WorkerReport::Installed { .. }
        | WorkerReport::Cleared(_)
        | WorkerReport::Evicted { .. }
        | WorkerReport::Error(_)
        | WorkerReport::Progress { .. }
        | WorkerReport::Ended => false,
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    use scenarium::WorkerReport;

    use crate::core::worker_outbox::Drained;

    /// Past what any test's worker needs to say a thing in.
    pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

    /// The reports `drain` hands out, up to one `last` takes, waiting for each of the worker's wakes
    /// on `woken` as the host loop does; what one drain took with it follows it.
    pub(crate) fn reports_until(
        woken: &Receiver<()>,
        mut drain: impl FnMut(&mut Drained),
        last: impl Fn(&WorkerReport) -> bool,
    ) -> Vec<WorkerReport> {
        let mut reports = Vec::new();
        loop {
            let mut drained = Drained::default();
            drain(&mut drained);
            reports.extend(drained.reports);
            if reports.iter().any(&last) {
                return reports;
            }
            woken
                .recv_timeout(PATIENCE)
                .unwrap_or_else(|_| panic!("the worker went quiet after {reports:?}"));
        }
    }
}

#[cfg(test)]
mod tests;
