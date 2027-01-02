//! [`WorkerOutbox`]: all the worker says that the next frame has not taken, in one order.

use std::collections::VecDeque;
use std::mem;
use std::sync::Mutex;

use common::MutexExt;
use scenarium::{DynamicValue, ProgramId, RunPhase, WorkerReport};

/// The worker's reports since the last drain, in the order posted, so a value never comes ahead of
/// the program that made it, and one the worker let go never comes at all.
///
/// Each report is merged as it is posted: a report the
/// [fold](crate::core::worker_record::WorkerRecord) would overwrite before a frame shows it goes. A
/// hidden window drains nothing, so a queue that kept each report would grow for as long as an event
/// loop runs. This one holds, back to the last structural report, at most one `Activity`, one
/// `Completed`, one `Fence` and the progress of the run after them, of each node's
/// steps the last; a structural report answers a command or ends the event loop, so the commands
/// bound their count. Refused: pausing the event loops while the window is
/// hidden, as a browser stops `requestAnimationFrame`, which would stop a Watch Directory too; a
/// `WorkerRecord` shared with the worker thread.
///
/// Of the values one node published it holds the last alone, whatever came between: a preview shows
/// the current one, and a full-resolution image takes hundreds of megabytes. A preview in a
/// compound is one program node per instance.
///
/// What a report logs is logged before it is posted ([`WorkerBridge`]), so a merge loses no log
/// line.
///
/// [`WorkerBridge`]: crate::core::worker_bridge::WorkerBridge
#[derive(Debug, Default)]
pub(crate) struct WorkerOutbox {
    pending: Mutex<VecDeque<WorkerReport>>,
}

impl WorkerOutbox {
    /// Add `report`, after removing what it supersedes. A clear and an eviction take the values
    /// whose pictures they take, so a value drained with one shows no more than a value drained
    /// ahead of it.
    pub(crate) fn post(&self, report: WorkerReport) {
        let mut released: Vec<DynamicValue> = Vec::new();
        let mut pending = self.pending.lock_unpoisoned();
        let since = pending
            .iter()
            .rposition(is_structural)
            .map_or(0, |at| at + 1);
        let mut at = 0;
        pending.retain_mut(|held| {
            let superseded = match held {
                WorkerReport::Published { program_id, value } => {
                    let takes = takes_value(&report, *program_id);
                    if takes {
                        released.push(mem::take(value));
                    }
                    takes
                }
                _ => at >= since && supersedes(&report, held),
            };
            at += 1;
            !superseded
        });
        pending.push_back(report);
        // The values may be hundreds of megabytes, freed once the frame can drain again.
        drop(pending);
        drop(released);
    }

    /// Swap all since the last drain into the empty `into`. The buffers trade places, so a drain
    /// allocates nothing.
    pub(crate) fn drain(&self, into: &mut VecDeque<WorkerReport>) {
        debug_assert!(into.is_empty(), "the last drain was folded whole");
        mem::swap(into, &mut *self.pending.lock_unpoisoned());
    }
}

/// A report no later one supersedes across: a program installed or cleared, an eviction, the
/// worker's end, or a worker error.
const fn is_structural(report: &WorkerReport) -> bool {
    match report {
        WorkerReport::Installed { .. }
        | WorkerReport::Cleared(_)
        | WorkerReport::Evicted { .. }
        | WorkerReport::Error(_)
        | WorkerReport::Ended => true,
        WorkerReport::Activity(_)
        | WorkerReport::Progress { .. }
        | WorkerReport::Published { .. }
        | WorkerReport::Completed(_)
        | WorkerReport::Fence(_) => false,
    }
}

/// Whether `report` takes the picture of a value `program_id` published before it.
fn takes_value(report: &WorkerReport, program_id: ProgramId) -> bool {
    match report {
        WorkerReport::Cleared(_) => true,
        WorkerReport::Evicted { program_ids, .. } => program_ids.contains(&program_id),
        WorkerReport::Published { program_id: by, .. } => *by == program_id,
        _ => false,
    }
}

/// Whether folding `new` after `old` leaves what folding `new` alone leaves: an `Activity`
/// overwrites the activity; a `Completed` replaces every node's results, and with them every
/// `Progress`, the activity, and the summary and RAM of an earlier one; a step replaces the step
/// before it of the same node; a fence answers for each before it.
fn supersedes(new: &WorkerReport, old: &WorkerReport) -> bool {
    match new {
        WorkerReport::Activity(_) => matches!(old, WorkerReport::Activity(_)),
        WorkerReport::Fence(_) => matches!(old, WorkerReport::Fence(_)),
        WorkerReport::Completed(_) => matches!(
            old,
            WorkerReport::Completed(_) | WorkerReport::Progress { .. } | WorkerReport::Activity(_)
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
        | WorkerReport::Published { .. }
        | WorkerReport::Ended => false,
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::collections::VecDeque;
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    use scenarium::WorkerReport;

    /// Past what any test's worker needs to say a thing in.
    pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

    /// The reports `drain` hands out, up to one `last` takes, waiting for each of the worker's wakes
    /// on `woken` as the host loop does; what one drain took with it follows it.
    pub(crate) fn reports_until(
        woken: &Receiver<()>,
        mut drain: impl FnMut(&mut VecDeque<WorkerReport>),
        last: impl Fn(&WorkerReport) -> bool,
    ) -> Vec<WorkerReport> {
        let mut reports = Vec::new();
        loop {
            let mut drained = VecDeque::new();
            drain(&mut drained);
            reports.extend(drained);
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
