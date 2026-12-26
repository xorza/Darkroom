//! The workspace builds background Tokio runtimes here. Dropping a runtime stops the tasks on it,
//! so its owner ends them first.

#![expect(
    clippy::disallowed_methods,
    reason = "the one route to building a runtime"
)]

use tokio::runtime::{Builder, Runtime};

use crate::thread;

#[derive(Debug, Clone, Copy)]
pub struct BgThreads {
    pub workers: usize,
    /// The most [`run_blocking`](crate::task::run_blocking) bodies that run at once, each on a
    /// thread started for it and kept a while for the next; one past them waits its turn, so no
    /// body may wait on another.
    pub blocking_max: usize,
}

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

    /// Run `f` with this runtime entered, so a `tokio::spawn` inside lands on it.
    pub fn enter<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self.runtime.enter();
        f()
    }

    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    /// End without waiting for work that does not return: its thread runs until the process exits.
    /// For a caller whose patience ran out; an ordinary drop joins.
    pub fn abandon(self) {
        self.runtime.shutdown_background();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use common::internals::alone::alone;
    use common::internals::running_threads;

    use crate::{BgRuntime, BgThreads, task};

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

    /// The runtime starts its workers and no more; eight blocking bodies at once take two
    /// threads, each pair meeting, so two run at a time and no third thread exists.
    #[test]
    fn a_runtime_runs_on_the_threads_it_is_given() {
        alone(|| {
            let total = || running_threads().values().sum::<usize>();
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
