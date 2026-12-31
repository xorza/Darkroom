//! [`Mailbox`]: everything that reaches a worker between two batches, merged as it arrives.

use std::collections::VecDeque;
use std::mem;
use std::sync::Mutex;

use common::{CancelToken, MutexExt};
use tokio::sync::Notify;

use crate::exec::program_event::ProgramEvent;
use crate::worker::batch_intent::BatchIntent;
use crate::worker::error::WorkerExited;
use crate::worker::protocol::WorkerMessage;

/// Merges host messages, loop events, cancellation and shutdown under one lock into batches, each a
/// [`BatchIntent`]: one graph op, program-bounded node lists, one entry per event. Like the
/// channel in tokio's `Notify` docs, its stored permit loses no wake with one consumer. A bounded
/// channel would make the host handle a full queue for edits merged anyway; `watch` cannot take
/// and reset the state.
///
/// - **A batch merges only messages that give what they would give one by one.** One that replaces
///   the program or the store closes a batch that owes cache work, which is about the program and
///   the store before it. Refused: one slot for the outgoing program's work, which loses the
///   eviction of a program that came and went inside one run; ids turned into paths at the post,
///   which gives the mailbox the store's layout; dropping the work, which loses what a person
///   saved.
/// - **A shutdown still does the cache work it owes, and starts no run.** The host's patience at
///   [`Worker::exit`](crate::Worker::exit) bounds it, as it bounds a flush under way.
#[derive(Debug)]
pub(crate) struct Mailbox {
    pending: Mutex<Pending>,
    wake: Notify,
    /// What the run in flight polls. Cancelled and reset only under `pending`'s lock, so a cancel
    /// lands before a batch is taken (voiding its runs) or after (stopping its run).
    cancel: CancelToken,
}

#[derive(Debug, Default)]
struct Pending {
    /// Batches closed by a message that replaced the program or the store their cache work is
    /// about, oldest first. One a document swap or save elsewhere made while one batch runs, so the
    /// commands bound them.
    sealed: VecDeque<BatchIntent>,
    /// The batch new posts merge into.
    intent: BatchIntent,
    /// Whether the batch last taken is a refresh alone.
    refreshing: bool,
    shutdown: bool,
    /// Set as the worker task ends: a post after it fails.
    closed: bool,
}

impl Pending {
    fn push(&mut self, msg: WorkerMessage) {
        if matches!(msg, WorkerMessage::Clear(_)) {
            self.wind_down();
        }
        if matches!(
            msg,
            WorkerMessage::Clear(_) | WorkerMessage::SetDiskStore(_)
        ) && self.intent.owes_cache_work()
        {
            self.sealed.push_back(mem::take(&mut self.intent));
        }
        self.intent.push(msg);
    }

    /// Every batch not taken yet, in the order the worker takes them.
    fn batches_mut(&mut self) -> impl Iterator<Item = &mut BatchIntent> {
        self.sealed.iter_mut().chain([&mut self.intent])
    }

    /// Leave of every batch what it does short of running anything.
    fn wind_down(&mut self) {
        for batch in self.batches_mut() {
            batch.wind_down();
        }
    }
}

/// What [`Mailbox::take_into`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Taken {
    /// A wake whose posts an earlier batch already took.
    Nothing,
    Batch,
    Shutdown,
}

impl Default for Mailbox {
    fn default() -> Self {
        Self {
            pending: Mutex::default(),
            wake: Notify::new(),
            cancel: CancelToken::new(),
        }
    }
}

impl Mailbox {
    pub(crate) fn post(
        &self,
        msgs: impl IntoIterator<Item = WorkerMessage>,
    ) -> Result<(), WorkerExited> {
        {
            let mut pending = self.pending.lock_unpoisoned();
            if pending.closed {
                return Err(WorkerExited);
            }
            for msg in msgs {
                pending.push(msg);
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    /// Merge an event the running loop fired, and wake the worker. Dropped once the worker is
    /// gone, as nothing is left to run it.
    pub(crate) fn fire(&self, event: ProgramEvent) {
        {
            let mut pending = self.pending.lock_unpoisoned();
            if pending.closed {
                return;
            }
            pending.intent.push_event(event);
        }
        self.wake.notify_one();
    }

    /// Forget every fired event not taken yet: the loop that fired them is stopped.
    pub(crate) fn void_events(&self) {
        self.retain_events(|_| false);
    }

    /// Keep of the fired events not taken yet those `keep` answers for.
    pub(crate) fn retain_events(&self, mut keep: impl FnMut(ProgramEvent) -> bool) {
        for batch in self.pending.lock_unpoisoned().batches_mut() {
            batch.retain_events(&mut keep);
        }
    }

    /// Void every run posted so far and cancel the run in flight, as the editor shows no run queue.
    pub(crate) fn cancel(&self) {
        let mut pending = self.pending.lock_unpoisoned();
        for batch in pending.batches_mut() {
            batch.void_runs();
        }
        self.cancel.cancel();
    }

    /// Void every refresh posted so far, and cancel the run in flight if it is a refresh alone.
    pub(crate) fn cancel_refresh(&self) {
        let mut pending = self.pending.lock_unpoisoned();
        for batch in pending.batches_mut() {
            batch.void_refresh();
        }
        if pending.refreshing {
            self.cancel.cancel();
        }
    }

    pub(crate) fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Ask the worker to end: the run in flight is cancelled, and the stream ends once the batches
    /// posted before did the cache work they owe.
    pub(crate) fn shut_down(&self) {
        {
            let mut pending = self.pending.lock_unpoisoned();
            pending.shutdown = true;
            self.cancel.cancel();
        }
        self.wake.notify_one();
    }

    pub(crate) fn shutting_down(&self) -> bool {
        self.pending.lock_unpoisoned().shutdown
    }

    /// Wait for a post since the last wait. Cancel-safe: a wait dropped after its wake passes the
    /// wake on, as `Notify` forwards it.
    pub(crate) async fn posted(&self) {
        self.wake.notified().await;
    }

    /// Take the oldest batch into `intent`, which is empty: a sealed one, else the pending one by a
    /// swap, so the next posts merge into the buffers `intent` held. The cancel is cleared in the
    /// same critical section, so a batch starts with no cancel a later one was meant for; a shutdown
    /// leaves it set, as nothing runs after one.
    pub(crate) fn take_into(&self, intent: &mut BatchIntent) -> Taken {
        debug_assert!(intent.is_empty(), "the worker applied its last batch whole");
        let mut pending = self.pending.lock_unpoisoned();
        let shutdown = pending.shutdown;
        if shutdown {
            pending.wind_down();
            if !pending.intent.owes_cache_work() {
                pending.intent.clear();
            }
        }
        if let Some(sealed) = pending.sealed.pop_front() {
            *intent = sealed;
        } else {
            mem::swap(intent, &mut pending.intent);
        }
        pending.refreshing = intent.is_refresh();
        if !shutdown {
            self.cancel.reset();
        }
        if intent.is_empty() {
            return if shutdown {
                Taken::Shutdown
            } else {
                Taken::Nothing
            };
        }
        // The wake of what is left may be the one that brought this take.
        if shutdown || !pending.sealed.is_empty() || !pending.intent.is_empty() {
            self.wake.notify_one();
        }
        Taken::Batch
    }

    pub(crate) fn close(&self) {
        self.pending.lock_unpoisoned().closed = true;
    }
}

#[cfg(test)]
mod tests;
