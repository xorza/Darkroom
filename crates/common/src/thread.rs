//! Named threads for diagnostics and profiling. Like `std::thread::spawn`, startup failure panics.
//! The message identifies the thread.

use std::thread::{self, Builder, JoinHandle, ScopedJoinHandle};

/// The longest name every system keeps whole: Linux cuts one at 15 bytes
/// ([pthread_setname_np(3)](https://man7.org/linux/man-pages/man3/pthread_setname_np.3.html)).
const NAME_LEN_MAX: usize = 15;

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
/// this returns, as `std::thread::scope` does.
pub fn scope<'env, T>(body: impl for<'scope> FnOnce(&Scope<'scope, 'env>) -> T) -> T {
    thread::scope(|inner| body(&Scope { inner }))
}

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

#[cfg(feature = "internals")]
pub mod internals {
    use std::collections::BTreeMap;

    use crate::platform;

    /// Count all process threads by name, including those started by libraries and drivers. Unnamed
    /// threads use the empty string. Linux threads inherit the creator's name until they run and set
    /// their own.
    pub fn running() -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for name in platform::internals::thread_names() {
            *counts.entry(name).or_insert(0) += 1;
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::panic;
    use std::sync::Barrier;

    use common::internals::alone::alone;

    use crate::thread;

    #[test]
    fn the_running_threads_count_by_name() {
        alone(|| {
            let named = || -> BTreeMap<String, usize> {
                let mut counts = thread::internals::running();
                counts.retain(|name, _| name.starts_with("count-"));
                counts
            };
            let before: usize = thread::internals::running().values().sum();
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
                let total: usize = thread::internals::running().values().sum();
                gate.wait();
                assert_eq!(
                    counts,
                    BTreeMap::from([("count-a".to_owned(), 1), ("count-b".to_owned(), 2)])
                );
                assert_eq!(total, before + 3);
            });
        });
    }

    #[test]
    fn a_name_is_one_every_system_keeps() {
        thread::spawn("fifteen-letters", || ()).join().unwrap();
        panic::catch_unwind(|| thread::spawn("sixteen--letters", || ())).unwrap_err();
    }
}
