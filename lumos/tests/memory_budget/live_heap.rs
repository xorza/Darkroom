//! [`LiveHeap`]: the bytes this binary's allocations hold, counted as the allocator serves them.

use crate::alone::alone;
use crate::session::Session;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

/// The process's allocator: [`System`], with a count of the bytes the allocations of every thread
/// but the harness's own hold, and the most they held since [`Self::restart_peak`].
///
/// The kernel's figure for the process is no measure of this: glibc keeps freed blocks in
/// per-thread arenas, so the resident set holds what no allocation does.
///
/// The harness's thread (libtest's main thread, which starts the test on a thread of its own and
/// waits for its result) allocates on its own time: its first wait builds the channel's waker,
/// inside a measurement when the test reaches one first. It is the one thread left out; every
/// other thread is counted, so the count is never less than what the work held.
#[derive(Debug)]
pub(crate) struct LiveHeap {
    live: AtomicIsize,
    peak: AtomicIsize,
    harness_seen: AtomicBool,
}

/// What a thread is to the count, decided at its first allocation or free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Unseen,
    /// The process's first thread to allocate, before it started any other: the harness's.
    Harness,
    Counted,
}

thread_local! {
    static ROLE: Cell<Role> = const { Cell::new(Role::Unseen) };
}

impl LiveHeap {
    pub(crate) const fn new() -> Self {
        Self {
            live: AtomicIsize::new(0),
            peak: AtomicIsize::new(0),
            harness_seen: AtomicBool::new(false),
        }
    }

    /// What the counted allocations hold. A counted thread may free a block the harness's
    /// allocated, so the figure is a difference, not a size.
    pub(crate) fn live_bytes(&self) -> isize {
        self.live.load(Ordering::Relaxed)
    }

    /// The most the counted allocations held since [`Self::restart_peak`].
    pub(crate) fn peak_bytes(&self) -> isize {
        self.peak.load(Ordering::Relaxed)
    }

    /// Count the peak again from what the counted allocations hold now, which this returns. The
    /// peak falls to the floor before `live` is read and takes it by `fetch_max`: a store of `live`
    /// read first would overwrite a higher peak another thread set between the read and the store.
    pub(crate) fn restart_peak(&self) -> isize {
        self.peak.store(isize::MIN, Ordering::Relaxed);
        let live = self.live_bytes();
        self.peak.fetch_max(live, Ordering::Relaxed);
        live
    }

    pub(crate) fn counts_this_thread(&self) -> bool {
        // A thread whose locals are gone is counted: a count can over-read, never under-read.
        ROLE.try_with(|role| {
            if role.get() == Role::Unseen {
                role.set(if self.harness_seen.swap(true, Ordering::Relaxed) {
                    Role::Counted
                } else {
                    Role::Harness
                });
            }
            role.get() == Role::Counted
        })
        .unwrap_or(true)
    }

    fn resized(&self, from: usize, to: usize) {
        if self.counts_this_thread() {
            let size = |bytes| isize::try_from(bytes).expect("an allocation fits in isize");
            let delta = size(to) - size(from);
            let live = self.live.fetch_add(delta, Ordering::Relaxed) + delta;
            self.peak.fetch_max(live, Ordering::Relaxed);
        }
    }
}

// SAFETY: every method returns what `System` returns for the same arguments, so `System`'s contract
// holds.
unsafe impl GlobalAlloc for LiveHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.resized(0, layout.size());
        // SAFETY: the caller upholds this method's `GlobalAlloc` contract, which is `System`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.resized(0, layout.size());
        // SAFETY: the caller upholds this method's `GlobalAlloc` contract, which is `System`'s.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        self.resized(layout.size(), 0);
        // SAFETY: the caller upholds this method's `GlobalAlloc` contract, which is `System`'s.
        unsafe { System.dealloc(pointer, layout) }
    }

    /// The new block counts before the old one goes: a block that moves is copied while both are
    /// held. A block that grows in place over-reads by the old size; it never under-reads.
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        self.resized(0, size);
        self.resized(layout.size(), 0);
        // SAFETY: the caller upholds this method's `GlobalAlloc` contract, which is `System`'s.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

/// A block that grows counts both its blocks at its peak: 4096 B reserved, then grown to 8192 B,
/// peaks at 4096 + 8192 = 12288 B, as a block that moves is copied while both are held, and keeps
/// 8192 B. Counting the growth as one change would read a peak of 8192 B.
#[test]
fn a_growth_counts_the_old_block_beside_the_new() {
    alone(|| {
        let session = Session::on_workers("lumos_budget_live_heap_realloc", 1);
        let measured = session.measure(|| {
            let mut bytes: Vec<u8> = Vec::with_capacity(4096);
            bytes.reserve_exact(8192);
            bytes
        });
        assert_eq!(measured.value.capacity(), 8192);
        assert_eq!(measured.peak_bytes, 12288);
        assert_eq!(measured.kept_bytes, 8192);
    });
}
