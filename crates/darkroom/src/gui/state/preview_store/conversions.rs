//! [`Conversions`]: the published values on their way to the store's cards.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use common::thread;
use lens::DisplayStretch;
use scenarium::{DynamicValue, ProgramId};

use crate::core::wake::Wake;
use crate::gui::state::preview_store::job::{Converted, Job, Ticket, Work};
use crate::gui::state::preview_store::job_queue::{self, Jobs};

/// Every publish still converting for its card, and the thread that works them off.
///
/// One background thread for the pixel work of a preview (reading an image back to the CPU,
/// downscaling it, converting it to RGBA8), so no frame pays for it; a full-sensor frame takes
/// hundreds of milliseconds. The main thread only registers the finished raster.
///
/// Each finished job wakes the host. The thread ends when the store drops its [`Jobs`].
#[derive(Debug)]
pub(super) struct Conversions {
    converting: HashMap<ProgramId, Converting>,
    last_ticket: Ticket,
    jobs: Jobs,
    results: Receiver<Converted>,
}

/// The publishes of one node still converting: every ticket from `oldest` to `newest`.
///
/// A node's results arrive in publish order, so a result in this span is newer than what the card
/// shows and lands even while a newer publish converts. Waiting for the newest alone would starve a
/// node that publishes faster than its frames convert.
#[derive(Debug, Clone, Copy)]
struct Converting {
    oldest: Ticket,
    newest: Ticket,
}

impl Conversions {
    pub(super) fn new(wake: Wake) -> Self {
        let (jobs, inbox) = job_queue::queue();
        let (sender, results) = mpsc::channel();
        thread::spawn("preview", move || {
            let outbox = Outbox {
                results: Some(sender),
                wake,
            };
            for job in inbox {
                if outbox.send(job.run()).is_err() {
                    return;
                }
            }
        });
        Self {
            converting: HashMap::new(),
            last_ticket: Ticket::default(),
            jobs,
            results,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.converting.is_empty()
    }

    pub(super) fn holds(&self, program_id: ProgramId) -> bool {
        self.converting.contains_key(&program_id)
    }

    /// Queue `value` for `program_id`'s card under `stretch`.
    pub(super) fn publish(
        &mut self,
        program_id: ProgramId,
        value: DynamicValue,
        stretch: DisplayStretch,
    ) {
        let ticket = self.begin(program_id);
        self.jobs().send(Job {
            program_id,
            ticket,
            stretch,
            work: Work::Thumbnail(value),
        });
    }

    /// The ticket of `program_id`'s newest publish, which starts now.
    pub(super) fn begin(&mut self, program_id: ProgramId) -> Ticket {
        let ticket = self.last_ticket.next();
        self.last_ticket = ticket;
        self.converting
            .entry(program_id)
            .and_modify(|span| span.newest = ticket)
            .or_insert(Converting {
                oldest: ticket,
                newest: ticket,
            });
        ticket
    }

    /// End publish `ticket` of `program_id`. `false` where the node has no pending conversion, as its
    /// value was removed or swept, or where a removal voided this publish.
    pub(super) fn end(&mut self, program_id: ProgramId, ticket: Ticket) -> bool {
        let Some(span) = self
            .converting
            .get_mut(&program_id)
            .filter(|span| ticket >= span.oldest)
        else {
            return false;
        };
        if ticket == span.newest {
            self.converting.remove(&program_id);
        } else {
            span.oldest = ticket.next();
        }
        true
    }

    /// Void every publish of the nodes `keep` refuses.
    pub(super) fn retain(&mut self, mut keep: impl FnMut(ProgramId) -> bool) {
        self.converting.retain(|&program_id, _| keep(program_id));
    }

    /// The thread's queue, which also takes what the store lets go of.
    pub(super) const fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// The next result, without waiting.
    ///
    /// # Panics
    ///
    /// When the converter thread panicked, after the results it sent before: while the store
    /// holds its [`Jobs`], the thread ends only so.
    pub(super) fn next_ready(&self) -> Option<Converted> {
        match self.results.try_recv() {
            Ok(converted) => Some(converted),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => panic!("the preview converter thread panicked"),
        }
    }
}

/// The converter thread's end of the results. It wakes the host for each, and for its own end, so
/// the frame after a panic finds the channel closed ([`Conversions::next_ready`]) and no wait for a
/// conversion goes on.
struct Outbox {
    /// `None` once dropped: the channel closes before the last wake.
    results: Option<Sender<Converted>>,
    wake: Wake,
}

/// The store is gone, and with it everyone who would read a result.
struct StoreGone;

impl Outbox {
    fn send(&self, converted: Converted) -> Result<(), StoreGone> {
        let results = self.results.as_ref().expect("the drop alone takes it");
        results.send(converted).map_err(|_| StoreGone)?;
        (self.wake)();
        Ok(())
    }
}

impl Drop for Outbox {
    fn drop(&mut self) {
        self.results = None;
        (self.wake)();
    }
}

#[cfg(test)]
mod test_internals {
    use crate::gui::state::preview_store::conversions::Conversions;
    use crate::gui::state::preview_store::job::Converted;

    impl Conversions {
        /// The next result, waiting for it, as production waits for the next frame.
        pub(crate) fn wait(&self) -> Converted {
            self.results
                .recv()
                .expect("the preview converter thread panicked")
        }

        /// How many publishes were queued.
        pub(crate) const fn publishes(&self) -> u64 {
            self.last_ticket.count()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fmt;
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::mpsc;
    use std::time::Duration;

    use lens::DisplayStretch;
    use scenarium::{CustomTypeId, CustomValue, DynamicValue, NodeId, ProgramId};

    use crate::core::wake;
    use crate::gui::state::preview_store::conversions::Conversions;
    use crate::gui::state::preview_store::job::{Card, Converted, Job, Outcome, Ticket, Work};
    use crate::gui::state::preview_store::job_queue;

    /// A conversion that panics wakes the host, which finds the thread gone: no wait for the
    /// picture goes on.
    #[test]
    fn a_conversion_that_panics_wakes_the_host() {
        /// A value with no text.
        #[derive(Debug)]
        struct NoText;

        impl fmt::Display for NoText {
            fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
                panic!("no text")
            }
        }

        impl CustomValue for NoText {
            fn custom_type_id(&self) -> CustomTypeId {
                CustomTypeId::literal("9605ce8a-d38f-4f09-bcdf-3e08d09a001f")
            }
        }

        let (wake, woken) = wake::test_internals::channel();
        let conversions = Conversions::new(wake);
        conversions.jobs().send(Job {
            program_id: ProgramId::from(NodeId::unique()),
            ticket: Ticket::default(),
            stretch: DisplayStretch::Linear,
            work: Work::Thumbnail(DynamicValue::from_custom(NoText)),
        });
        woken
            .recv_timeout(Duration::from_secs(10))
            .expect("the thread's end wakes the host");
        let ready = AssertUnwindSafe(|| conversions.next_ready());
        let payload = panic::catch_unwind(ready).expect_err("the thread is gone");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the preview converter thread panicked")
        );
    }

    /// A converter whose thread is gone hands out the result the thread sent first, then panics.
    #[test]
    #[should_panic(expected = "the preview converter thread panicked")]
    fn a_dead_converter_thread_panics_after_its_results() {
        let (jobs, inbox) = job_queue::queue();
        drop(inbox);
        let (outbox, results) = mpsc::channel();
        let program_id = ProgramId::from(NodeId::unique());
        outbox
            .send(Converted {
                program_id,
                ticket: Ticket::default(),
                outcome: Outcome::Card(Card::Text("7".to_owned())),
            })
            .unwrap();
        drop(outbox);
        let conversions = Conversions {
            converting: HashMap::new(),
            last_ticket: Ticket::default(),
            jobs,
            results,
        };

        let first = conversions
            .next_ready()
            .expect("the result sent before the thread died");
        assert_eq!(first.program_id, program_id);
        conversions.next_ready();
    }
}
