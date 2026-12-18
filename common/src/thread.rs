//! Threads: the one route to spawning one outside `common`, as `clippy.toml` holds. Every thread
//! has a name, so a debugger, a profiler and a panic message say whose it is. The OS failing to
//! start a thread is no case a caller handles: it panics, naming the thread, as
//! `std::thread::spawn` does.

#[cfg(feature = "internals")]
use std::collections::BTreeMap;
use std::thread::{self, Builder, JoinHandle, ScopedJoinHandle};

#[cfg(feature = "internals")]
use crate::platform;

/// The longest name every system keeps whole: Linux cuts one at 15 bytes
/// ([pthread_setname_np(3)](https://man7.org/linux/man-pages/man3/pthread_setname_np.3.html)), and
/// [`running`] reads the names back from the system.
const NAME_LEN_MAX: usize = 15;

/// `name`, which every system keeps whole.
///
/// # Panics
///
/// Past 15 bytes.
pub(crate) fn checked_name(name: impl Into<String>) -> String {
    let name = name.into();
    assert!(
        name.len() <= NAME_LEN_MAX,
        "Linux cuts the thread name {name:?}"
    );
    name
}

/// The threads this process runs now, counted by name: the system's own list, so it holds the
/// threads a library, a driver or the system started too. A thread with no name counts under the
/// empty one; on Linux there is none, as a thread starts with the name of the one that started it.
/// A new thread sets its own name, so it counts under its first until it runs.
#[cfg(feature = "internals")]
pub fn running() -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for name in platform::internals::thread_names() {
        *counts.entry(name).or_insert(0) += 1;
    }
    counts
}

/// Run `body` on a new thread named `name`, of at most 15 bytes.
pub fn spawn<T: Send + 'static>(
    name: impl Into<String>,
    body: impl FnOnce() -> T + Send + 'static,
) -> JoinHandle<T> {
    let name = checked_name(name);
    Builder::new()
        .name(name.clone())
        .spawn(body)
        .unwrap_or_else(|error| panic!("the OS starts thread {name}: {error}"))
}

/// `body` with a [`Scope`] its threads borrow from; every thread spawned in it is joined before
/// this returns, as `std::thread::scope` joins them.
pub fn scope<'env, T>(body: impl for<'scope> FnOnce(&Scope<'scope, 'env>) -> T) -> T {
    thread::scope(|inner| body(&Scope { inner }))
}

/// The threads a [`scope`] joins.
#[derive(Debug)]
pub struct Scope<'scope, 'env> {
    inner: &'scope thread::Scope<'scope, 'env>,
}

impl<'scope> Scope<'scope, '_> {
    pub fn spawn<T: Send + 'scope>(
        &self,
        name: impl Into<String>,
        body: impl FnOnce() -> T + Send + 'scope,
    ) -> ScopedJoinHandle<'scope, T> {
        let name = checked_name(name);
        Builder::new()
            .name(name.clone())
            .spawn_scoped(self.inner, body)
            .unwrap_or_else(|error| panic!("the OS starts thread {name}: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::panic;
    use std::sync::Barrier;

    use common::internals::alone::alone;

    use crate::thread;

    /// Each running thread counts under its name, and one that ended does not.
    #[test]
    fn the_running_threads_count_by_name() {
        alone(|| {
            let named = || -> BTreeMap<String, usize> {
                let mut counts = thread::running();
                counts.retain(|name, _| name.starts_with("count-"));
                counts
            };
            let before: usize = thread::running().values().sum();
            let gate = Barrier::new(4);
            thread::scope(|scope| {
                for name in ["count-a", "count-b", "count-b"] {
                    scope.spawn(name, || {
                        gate.wait();
                        gate.wait();
                    });
                }
                // Past the first wait each has run, and so has its name.
                gate.wait();
                let counts = named();
                let total: usize = thread::running().values().sum();
                gate.wait();
                assert_eq!(
                    counts,
                    BTreeMap::from([("count-a".to_owned(), 1), ("count-b".to_owned(), 2)])
                );
                assert_eq!(total, before + 3);
            });
        });
    }

    /// 15 bytes name a thread, and 16 are refused on every system.
    #[test]
    fn a_name_is_one_every_system_keeps() {
        thread::spawn("fifteen-letters", || ()).join().unwrap();
        panic::catch_unwind(|| thread::spawn("sixteen--letters", || ())).unwrap_err();
    }
}
