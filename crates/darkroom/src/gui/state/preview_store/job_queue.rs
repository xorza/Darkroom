//! [`Jobs`]: the preview converter's queue, which holds at most one waiting conversion of each
//! kind a node, so a node that publishes faster than its values convert holds two values, the one
//! converting and the newest.

use common::{CondvarExt, MutexExt};
use std::collections::VecDeque;
use std::fmt;
use std::mem;
use std::sync::{Arc, Condvar, Mutex};

use palantir::Image as Raster;
use scenarium::DynamicValue;

use crate::gui::state::preview_store::preview_converter::Job;

/// Where the store queues jobs. The converter thread's [`Inbox`] ends once it is dropped.
pub(super) struct Jobs(Arc<Shared>);

/// The converter thread's end of the queue.
pub(super) struct Inbox(Arc<Shared>);

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// What nothing shows any more, for the converter thread to free: at most what the store lets
    /// go of during one conversion.
    retired: Vec<Retired>,
    /// Whether the [`Jobs`] is dropped, which ends the [`Inbox`].
    closed: bool,
    /// Whether the [`Inbox`] is alive: it dies only with the thread, which panicked then.
    inbox: bool,
}

/// Pixels the store let go of. Freeing a full-sensor image takes a system more than ten
/// milliseconds, so no frame does it.
#[derive(Debug)]
#[expect(dead_code, reason = "held only to be dropped on the converter thread")]
pub(super) enum Retired {
    /// The published value of an image, which its card held.
    Source(DynamicValue),
    /// A full raster whose image no longer waits for it.
    Full(Raster),
}

/// A queue's two ends.
pub(super) fn queue() -> (Jobs, Inbox) {
    let shared = Arc::new(Shared {
        queue: Mutex::new(Queue {
            inbox: true,
            ..Queue::default()
        }),
        ready: Condvar::new(),
    });
    (Jobs(Arc::clone(&shared)), Inbox(shared))
}

impl Jobs {
    /// Queue `job`. It replaces the one of its node and kind still waiting, where it waits, and the
    /// replaced value is retired unconverted.
    ///
    /// # Panics
    ///
    /// When the converter thread panicked: a broken invariant, not a condition to carry on from.
    pub(super) fn send(&self, job: Job) {
        let mut queue = self.0.queue.lock_unpoisoned();
        let queue = &mut *queue;
        assert!(queue.inbox, "the preview converter thread panicked");
        let waiting = queue.jobs.iter_mut().find(|waiting| {
            waiting.program_id == job.program_id
                && mem::discriminant(&waiting.work) == mem::discriminant(&job.work)
        });
        match waiting {
            Some(waiting) => {
                let replaced = mem::replace(waiting, job);
                queue
                    .retired
                    .push(Retired::Source(replaced.work.into_source()));
            }
            None => queue.jobs.push_back(job),
        }
        self.0.ready.notify_one();
    }

    /// Take out the waiting jobs `keep` refuses, their values retired unconverted.
    pub(super) fn retain(&self, mut keep: impl FnMut(&Job) -> bool) {
        let mut queue = self.0.queue.lock_unpoisoned();
        let Queue { jobs, retired, .. } = &mut *queue;
        let mut idx = 0;
        while let Some(job) = jobs.get(idx) {
            if keep(job) {
                idx += 1;
                continue;
            }
            let job = jobs.remove(idx).expect("the job just read");
            retired.push(Retired::Source(job.work.into_source()));
        }
        if !retired.is_empty() {
            self.0.ready.notify_one();
        }
    }

    /// Hand `values` to the converter thread to free, after the conversion it is at.
    pub(super) fn retire(&self, values: impl IntoIterator<Item = Retired>) {
        let mut values = values.into_iter().peekable();
        if values.peek().is_none() {
            return;
        }
        self.0.queue.lock_unpoisoned().retired.extend(values);
        self.0.ready.notify_one();
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.0.queue.lock_unpoisoned().closed = true;
        self.0.ready.notify_one();
    }
}

impl Iterator for Inbox {
    type Item = Job;

    /// The next job, once what was retired is freed, off the lock the frame takes.
    fn next(&mut self) -> Option<Job> {
        let mut queue = self.0.queue.lock_unpoisoned();
        loop {
            let retired = mem::take(&mut queue.retired);
            if !retired.is_empty() {
                drop(queue);
                drop(retired);
                queue = self.0.queue.lock_unpoisoned();
                continue;
            }
            if let Some(job) = queue.jobs.pop_front() {
                return Some(job);
            }
            if queue.closed {
                return None;
            }
            queue = self.0.ready.wait_unpoisoned(queue);
        }
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.0.queue.lock_unpoisoned().inbox = false;
    }
}

impl fmt::Debug for Jobs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Jobs")
            .field("waiting", &self.0.queue.lock_unpoisoned().jobs.len())
            .finish()
    }
}

impl fmt::Debug for Inbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inbox")
            .field("waiting", &self.0.queue.lock_unpoisoned().jobs.len())
            .finish()
    }
}

#[cfg(test)]
mod test_internals {
    use common::MutexExt;

    use crate::gui::state::preview_store::job_queue::Jobs;

    impl Jobs {
        /// How many conversions wait, the one at work aside.
        pub(crate) fn waiting(&self) -> usize {
            self.0.queue.lock_unpoisoned().jobs.len()
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::UVec2;
    use scenarium::{DynamicValue, NodeId, ProgramId};

    use lens::DisplayStretch;

    use crate::gui::state::preview_store::job_queue::queue;
    use crate::gui::state::preview_store::preview_converter::{Job, Ticket, Work};

    fn job(program_id: ProgramId, ticket: Ticket, work: Work) -> Job {
        Job {
            program_id,
            ticket,
            stretch: DisplayStretch::Linear,
            work,
        }
    }

    /// A node's second conversion of a kind replaces its first where it waits, and one of the other
    /// kind or of another node queues behind it; a job `retain` refuses is gone. The inbox hands
    /// the rest out in that order and ends once the sender is dropped and nothing waits.
    #[test]
    fn a_newer_job_replaces_the_one_waiting_and_the_inbox_ends_with_its_sender() {
        let [a, b, gone] = [(); 3].map(|()| ProgramId::from(NodeId::unique()));
        let tickets: Vec<Ticket> = (0..6)
            .scan(Ticket::default(), |ticket, _| {
                *ticket = ticket.next();
                Some(*ticket)
            })
            .collect();
        let thumbnail = |value: i64| Work::Thumbnail(DynamicValue::from(value));
        let full = |value: i64| Work::Full {
            source: DynamicValue::from(value),
            texels: UVec2::ONE,
        };
        let (jobs, inbox) = queue();
        jobs.send(job(a, tickets[0], thumbnail(1)));
        jobs.send(job(b, tickets[1], thumbnail(2)));
        jobs.send(job(a, tickets[2], full(3)));
        jobs.send(job(a, tickets[3], thumbnail(4)));
        jobs.send(job(gone, tickets[4], thumbnail(5)));
        jobs.send(job(a, tickets[5], full(6)));
        jobs.retain(|job| job.program_id != gone);
        drop(jobs);

        let order: Vec<(ProgramId, Ticket, String)> = inbox
            .map(|job| {
                let work = match job.work {
                    Work::Thumbnail(value) => format!("card {value}"),
                    Work::Full { source, .. } => format!("full {source}"),
                };
                (job.program_id, job.ticket, work)
            })
            .collect();
        assert_eq!(
            order,
            [
                (a, tickets[3], "card 4".to_string()),
                (b, tickets[1], "card 2".to_string()),
                (a, tickets[5], "full 6".to_string()),
            ]
        );
    }
}
