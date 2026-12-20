//! [`PerWorker`]: scratch a parallel loop's bodies take one worker's share of.

use crate::mutex_ext::MutexExt;
use std::sync::{Mutex, MutexGuard};

use crate::par;

/// Reusable scratch for each pool worker plus one slot outside the pool. Rayon's `map_init`
/// allocates per split, so worker count alone cannot bound it.
///
/// [`par`] forbids nested loops to keep each slot exclusive. [`get`](Self::get) checks the borrow
/// too, catching guards held across parallel calls and reentry from other libraries.
#[derive(Debug)]
pub struct PerWorker<S> {
    slots: Box<[Slot<S>]>,
}

/// One worker's slot, alone on its cache lines: every body writes its slot's lock, and a lock
/// beside another worker's would make the two cores take the line from each other on each body.
/// 128 bytes covers the pair of lines x86's adjacent-line prefetch fetches together and Apple's
/// 128-byte lines.
#[derive(Debug)]
#[repr(align(128))]
struct Slot<S>(Mutex<S>);

impl<S: Default> Default for PerWorker<S> {
    /// [`Self::new`] with each slot `S::default()`.
    fn default() -> Self {
        Self::new(S::default)
    }
}

impl<S> PerWorker<S> {
    /// A slot for each worker [`par::threads`] counts and one for the threads outside the pool,
    /// each made by `init`.
    pub fn new(mut init: impl FnMut() -> S) -> Self {
        Self {
            slots: (0..=par::threads())
                .map(|_| Slot(Mutex::new(init())))
                .collect(),
        }
    }

    /// The slots this holds, the count a memory figure multiplies: one for each worker and one for
    /// the threads outside the pool.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// The calling worker's slot, or, for a body rayon runs on its caller's own thread, as it runs
    /// a loop it does not split, the slot outside the pool. Callers outside the pool share that
    /// one and wait for it in turn, so one that takes it again while it holds it waits forever,
    /// where a worker would panic: frame slots on plain threads may share an owner's slots.
    ///
    /// # Panics
    /// On a worker past the pool it was made for, or while a worker's slot is already taken.
    pub fn get(&self) -> MutexGuard<'_, S> {
        let (outside, workers) = self.slots.split_last().expect("one slot outside the pool");
        let Some(idx) = rayon::current_thread_index() else {
            return outside.0.lock_unpoisoned();
        };
        let slot = workers.get(idx).unwrap_or_else(|| {
            panic!(
                "worker {idx} has no slot of {}: made for a smaller pool",
                workers.len()
            )
        });
        slot.0.try_lock_unpoisoned().unwrap_or_else(|| {
            panic!(
                "worker {idx}'s slot is taken: a guard held across parallel work, or slots two \
                 pools share"
            )
        })
    }

    /// Every slot, for the owner to read or reset between runs.
    pub fn iter_mut(&mut self) -> impl ExactSizeIterator<Item = &mut S> {
        self.slots
            .iter_mut()
            .map(|slot| slot.0.get_mut_unpoisoned())
    }
}
