//! [`alone`]: each test's measurement in a process with nothing else to count.

use common::WorkerPool;
use common::internals::alone;

/// Run `body` as [`alone::alone`] does.
///
/// The heap's count is every thread's but the harness's, and in one process other tests run
/// beside a measurement, and a finished test's thread frees what it held as it exits. In the
/// child, the only threads are the harness's, which [`LiveHeap`](crate::live_heap::LiveHeap)
/// leaves out, and the work's, so every byte counted is the measured work's, whichever of its
/// threads allocates it. The session's pool makes the test's thread its first worker, and the
/// body is the test's top-level code all the same.
pub(crate) fn alone(body: impl FnOnce()) {
    alone::alone(|| WorkerPool::top_level(body));
}
