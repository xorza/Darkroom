//! Parallel work on rayon's global pool.
//!
//! A worker that blocks in a rayon call runs other queued jobs on its own stack, so a parallel
//! loop started inside another loop's body puts that body's state under unrelated work: per-worker
//! scratch stops being exclusive and every per-worker memory figure is wrong. Rayon has no way to
//! isolate the inner work (oneTBB's `this_task_arena::isolate` is the reference answer), so a
//! loop body never starts parallel work.
//!
//! Each entry point checks the rule. Top-level code never runs on a pool worker: callers are the
//! application's own threads, and [`slots`] runs its jobs on plain threads, as Polars moves
//! blocking work off its pool. So a caller on a worker is a loop's body, and the entry point
//! panics. A loop rayon does not split, one of one item, runs its body on the caller's own
//! thread, which is no worker and so waits without taking other jobs; a parallel loop passes
//! there.
//!
//! A check at run time, not a token: a `Par` value taken by every function on a path to a loop
//! would refuse nesting at compile time, but threads a parameter through every signature. A
//! second pool does not isolate either: a worker that waits on another pool still runs its own
//! pool's jobs.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the one route to rayon's pool"
)]

pub(super) mod per_worker;
#[cfg(feature = "internals")]
pub(super) mod worker_pool;

use crate::mutex_ext::MutexExt;
use std::ops::RangeBounds;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::ThreadPoolBuilder;
use rayon::iter::{
    IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator,
    IntoParallelRefMutIterator, ParallelDrainRange, ParallelExtend, ParallelIterator,
};
use rayon::slice::{
    Chunks, ChunksExact, ChunksExactMut, ChunksMut, Iter, IterMut, ParallelSlice, ParallelSliceMut,
};
use rayon::vec::Drain;

use crate::thread;

/// The bytes a worker copies at once in [`copy_from_slice`]: a copy gains nothing from larger pieces
/// ([coreutils' measurements](https://github.com/coreutils/coreutils/blob/master/src/ioblksize.h)),
/// and an image is still many times the workers' count.
const COPY_PIECE_BYTES: usize = 256 * 1024;

/// Start the global rayon pool at program startup, with one `par-{idx}` worker per core as counted
/// by rayon. Tests and benches let rayon start unnamed workers lazily.
///
/// # Panics
/// If the pool is already running.
pub fn start() {
    ThreadPoolBuilder::new()
        .thread_name(|idx| format!("par-{idx}"))
        .build_global()
        .expect("nothing uses rayon's pool before the program starts it");
}

/// The workers a parallel loop spreads over, the count a per-worker memory figure multiplies.
pub fn threads() -> usize {
    rayon::current_num_threads()
}

/// `items.par_iter()`.
///
/// # Panics
/// In a parallel loop's body, as every entry point here does.
pub fn iter<T: Sync>(items: &[T]) -> Iter<'_, T> {
    enter();
    items.par_iter()
}

/// `items.par_iter_mut()`.
pub fn iter_mut<T: Send>(items: &mut [T]) -> IterMut<'_, T> {
    enter();
    items.par_iter_mut()
}

/// `items.into_par_iter()`.
pub fn into_iter<I: IntoParallelIterator>(items: I) -> I::Iter {
    enter();
    items.into_par_iter()
}

/// `items.par_chunks(size)`.
pub fn chunks<T: Sync>(items: &[T], size: usize) -> Chunks<'_, T> {
    enter();
    items.par_chunks(size)
}

/// `items.par_chunks_exact(size)`.
pub fn chunks_exact<T: Sync>(items: &[T], size: usize) -> ChunksExact<'_, T> {
    enter();
    items.par_chunks_exact(size)
}

/// `items.par_chunks_mut(size)`.
pub fn chunks_mut<T: Send>(items: &mut [T], size: usize) -> ChunksMut<'_, T> {
    enter();
    items.par_chunks_mut(size)
}

/// `items.par_chunks_exact_mut(size)`.
pub fn chunks_exact_mut<T: Send>(items: &mut [T], size: usize) -> ChunksExactMut<'_, T> {
    enter();
    items.par_chunks_exact_mut(size)
}

/// `items.par_drain(range)`.
pub fn drain<T: Send>(items: &mut Vec<T>, range: impl RangeBounds<usize>) -> Drain<'_, T> {
    enter();
    items.par_drain(range)
}

/// `target.par_extend(items)`.
pub fn extend<T: Send>(target: &mut Vec<T>, items: impl IntoParallelIterator<Item = T>) {
    enter();
    target.par_extend(items);
}

/// `target.copy_from_slice(source)` over the pool, a piece of at most 256 KiB at a time.
///
/// # Panics
/// When the slices differ in length.
pub fn copy_from_slice<T: Copy + Send + Sync>(target: &mut [T], source: &[T]) {
    assert_eq!(target.len(), source.len(), "a copy between two lengths");
    let piece = COPY_PIECE_BYTES / size_of::<T>().max(1);
    chunks_mut(target, piece.max(1))
        .zip(chunks(source, piece.max(1)))
        .for_each(|(target, source)| target.copy_from_slice(source));
}

/// What [`slots`] runs for each index, on the slot it is given: a name for each closure that does.
/// Nothing implements it by hand.
pub trait SlotJob<S, R, E>: Fn(&mut S, usize) -> Result<R, E> + Sync {}

impl<S, R, E, F> SlotJob<S, R, E> for F where F: Fn(&mut S, usize) -> Result<R, E> + Sync {}

/// [`SlotJob`] for [`slots_owned`], given the index's item too.
pub trait OwnedSlotJob<T, S, R, E>: Fn(&mut S, usize, T) -> Result<R, E> + Sync {}

impl<T, S, R, E, F> OwnedSlotJob<T, S, R, E> for F where
    F: Fn(&mut S, usize, T) -> Result<R, E> + Sync
{
}

/// Run `job` over `0..len` with up to `slots.len()` jobs in flight. Results retain index order.
///
/// Each slot has a dedicated thread so jobs can start parallel loops safely. Free slots take the
/// next index without waiting for a batch. After a failure, no new indices beyond it start. Running
/// jobs finish, and the lowest failing index determines the error, as in a sequential map.
///
/// # Panics
/// With no slots or inside a parallel loop.
pub fn slots<S, R, E>(len: usize, slots: &mut [S], job: impl SlotJob<S, R, E>) -> Result<Vec<R>, E>
where
    S: Send,
    R: Send,
    E: Send,
{
    assert!(!slots.is_empty(), "a bounded map needs at least one slot");
    enter();
    let next = AtomicUsize::new(0);
    // `Relaxed`: a stop hint that publishes no data, since the outcomes are read after the scope
    // joins. A slot that reads it late runs an index past the failure, whose result is dropped.
    let lowest_failure = AtomicUsize::new(usize::MAX);
    let mut outcomes: Vec<SlotOutcome<R, E>> =
        slots.iter().map(|_| SlotOutcome::default()).collect();
    thread::scope(|scope| {
        // A slot past the last index would find none: no thread for it.
        let busy = slots.iter_mut().zip(&mut outcomes).take(len);
        for (idx, (slot, outcome)) in busy.enumerate() {
            let (next, lowest_failure, job) = (&next, &lowest_failure, &job);
            scope.spawn(format!("slot-{idx}"), move || {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= len || idx > lowest_failure.load(Ordering::Relaxed) {
                        break;
                    }
                    match job(slot, idx) {
                        Ok(value) => outcome.values.push(Indexed { idx, value }),
                        Err(error) => {
                            lowest_failure.fetch_min(idx, Ordering::Relaxed);
                            outcome.failure = Some(Indexed { idx, value: error });
                            return;
                        }
                    }
                }
            });
        }
    });

    let mut ordered: Vec<Option<R>> = (0..len).map(|_| None).collect();
    let mut first_failure: Option<Indexed<E>> = None;
    for outcome in outcomes {
        for Indexed { idx, value } in outcome.values {
            ordered[idx] = Some(value);
        }
        if let Some(failure) = outcome.failure
            && first_failure
                .as_ref()
                .is_none_or(|first| failure.idx < first.idx)
        {
            first_failure = Some(failure);
        }
    }
    if let Some(failure) = first_failure {
        return Err(failure.value);
    }
    Ok(ordered
        .into_iter()
        .map(|value| value.expect("each index below len is claimed by exactly one slot"))
        .collect())
}

/// Like [`slots`], moving each input into its job so it is freed as soon as the output is ready.
///
/// # Panics
/// As [`slots`] does.
pub fn slots_owned<T, S, R, E>(
    items: Vec<T>,
    slots: &mut [S],
    job: impl OwnedSlotJob<T, S, R, E>,
) -> Result<Vec<R>, E>
where
    T: Send,
    S: Send,
    R: Send,
    E: Send,
{
    let cells: Vec<Mutex<Option<T>>> = items
        .into_iter()
        .map(|item| Mutex::new(Some(item)))
        .collect();
    self::slots(cells.len(), slots, |slot, idx| {
        let item = cells[idx]
            .lock_unpoisoned()
            .take()
            .expect("each index is claimed by exactly one slot");
        job(slot, idx, item)
    })
}

/// The check every entry point here runs, for a wrapper around another crate's function that
/// starts parallel work of its own.
///
/// # Panics
/// On a pool worker, where only a parallel loop's body runs.
pub fn enter() {
    assert!(
        outside_body(),
        "a parallel loop's body starts no parallel work: a worker waiting on it would run other \
         jobs on its stack"
    );
}

fn outside_body() -> bool {
    #[cfg(feature = "internals")]
    if worker_pool::WorkerPool::is_top_level() {
        return true;
    }
    rayon::current_thread_index().is_none()
}

/// What one slot of [`slots`] finished with: the values of its indices, and the failure that
/// stopped it, if any.
#[derive(Debug)]
struct SlotOutcome<R, E> {
    values: Vec<Indexed<R>>,
    failure: Option<Indexed<E>>,
}

impl<R, E> Default for SlotOutcome<R, E> {
    fn default() -> Self {
        Self {
            values: Vec::new(),
            failure: None,
        }
    }
}

#[derive(Debug)]
struct Indexed<T> {
    idx: usize,
    value: T,
}

#[cfg(test)]
mod tests;
