//! [`Conversions`]: the published values on their way to the store's cards.

use std::collections::HashMap;

use lens::DisplayStretch;
use scenarium::{DynamicValue, ProgramId};

use crate::core::wake::Wake;
use crate::gui::state::preview_store::job_queue::Jobs;
use crate::gui::state::preview_store::preview_converter::{
    Converted, Job, PreviewConverter, Ticket, Work,
};

/// Every publish still converting for its card, and the converter that works them off.
#[derive(Debug)]
pub(super) struct Conversions {
    converting: HashMap<ProgramId, Converting>,
    last_ticket: Ticket,
    converter: PreviewConverter,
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
        Self {
            converting: HashMap::new(),
            last_ticket: Ticket::default(),
            converter: PreviewConverter::new(wake),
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

    /// The converter's queue, which also takes what the store lets go of.
    pub(super) const fn jobs(&self) -> &Jobs {
        self.converter.jobs()
    }

    /// The next result, without waiting; see [`PreviewConverter::ready`].
    pub(super) fn next_ready(&self) -> Option<Converted> {
        self.converter.ready().next()
    }
}

#[cfg(test)]
mod test_internals {
    use crate::gui::state::preview_store::conversions::Conversions;
    use crate::gui::state::preview_store::preview_converter::Converted;

    impl Conversions {
        /// The next result, waiting for it, as production waits for the next frame.
        pub(crate) fn wait(&self) -> Converted {
            self.converter.wait()
        }

        /// How many publishes were queued.
        pub(crate) const fn publishes(&self) -> u64 {
            self.last_ticket.count()
        }
    }
}
