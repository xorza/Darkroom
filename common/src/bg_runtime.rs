//! The workspace builds background Tokio runtimes here. The runtime must outlive the value
//! constructed inside it, since dropping it stops that value's tasks. Field order enforces this.

use tokio::runtime::{Builder, Runtime};

use crate::thread;

/// The threads a [`BgRuntime`] runs on.
#[derive(Debug, Clone, Copy)]
pub struct BgThreads {
    /// The threads its tasks run on, all started with it.
    pub workers: usize,
    /// The most [`run_blocking`](crate::task::run_blocking) bodies that run at once, each on a
    /// thread started for it and kept a while for the next; one past them waits its turn, so no
    /// body may wait on another.
    pub blocking_max: usize,
}

/// A dedicated background tokio runtime, held for its `Drop` after the value it hosts.
#[derive(Debug)]
pub struct BgRuntime {
    runtime: Runtime,
}

impl BgRuntime {
    /// Starts a named Tokio runtime with all drivers enabled. Explicit counts avoid Tokio's
    /// defaults of one worker per core and 512 blocking threads
    /// ([`Builder`](https://docs.rs/tokio/latest/tokio/runtime/struct.Builder.html)). Panics on
    /// startup failure.
    pub fn new(name: impl Into<String>, threads: BgThreads) -> Self {
        let name = thread::checked_name(name);
        let runtime = Builder::new_multi_thread()
            .thread_name(name.clone())
            .worker_threads(threads.workers)
            .max_blocking_threads(threads.blocking_max)
            .enable_all()
            .build()
            .unwrap_or_else(|error| panic!("the OS starts the {name} runtime: {error}"));
        Self { runtime }
    }

    /// Run `f` with this runtime entered, so any `tokio::spawn` inside `f`
    /// lands on it.
    pub fn enter<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self.runtime.enter();
        f()
    }

    /// Drive shutdown work on the owned runtime before its threads are dropped.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use common::internals::alone::alone;

    use crate::{BgRuntime, BgThreads, task, thread};

    const THREADS: BgThreads = BgThreads {
        workers: 3,
        blocking_max: 2,
    };

    #[test]
    fn enter_spawns_on_owned_runtime_and_block_on_joins_the_task() {
        let rt = BgRuntime::new("bg-runtime-test", THREADS);
        let task = rt.enter(|| tokio::spawn(async { 42 }));
        assert_eq!(rt.block_on(task).unwrap(), 42);
    }

    /// The runtime starts its workers and no more, and eight blocking bodies at once take two
    /// threads: each pair meets, so two run at a time, and the thread count holds no third.
    #[test]
    fn a_runtime_runs_on_the_threads_it_is_given() {
        alone(|| {
            let total = || thread::running().values().sum::<usize>();
            let before = total();
            let rt = BgRuntime::new("bg-runtime-test", THREADS);
            assert_eq!(total(), before + 3);

            let pair = Arc::new(Barrier::new(2));
            let bodies = rt.enter(|| {
                [(); 8].map(|()| {
                    let pair = Arc::clone(&pair);
                    tokio::spawn(task::run_blocking(move || {
                        pair.wait();
                    }))
                })
            });
            for body in bodies {
                rt.block_on(body).unwrap().unwrap();
            }
            assert_eq!(total(), before + 5);
        });
    }
}
