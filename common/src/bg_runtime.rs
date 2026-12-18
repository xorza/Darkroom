//! A dedicated background tokio runtime: the one route to building one outside `common`, as
//! `clippy.toml` holds.
//!
//! An owner builds one, `enter`s it just long enough to construct its tokio-spawning inner
//! value, then holds it for its `Drop` — dropping the runtime shuts down the threads that value's
//! tasks run on. The wrapper exists to make that drop order a property of the type rather than a
//! comment on a field: declared after the value, so it drops after it.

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
    /// Build a fresh multi-thread runtime with all drivers enabled, its `threads` named `name`.
    /// The counts are the owner's to state: tokio's own are a worker a core and 512 blocking
    /// threads ([`Builder`](https://docs.rs/tokio/latest/tokio/runtime/struct.Builder.html)).
    /// The OS failing to start it panics, naming it, as a thread that cannot start does.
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
