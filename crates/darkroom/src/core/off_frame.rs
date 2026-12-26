//! [`OffFrame`]: one value computed on a thread of its own.

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver};
use std::thread::Result as Caught;

use common::thread;

use crate::core::wake::Wake;

/// One value that a thread of its own computes off the frame. The thread wakes the host once its
/// value, or its panic, is there to take.
///
/// **A background thread hands its panic over as its result**, so the frame that waits for the value
/// panics with the cause. The panic is only ever resumed or dropped with the value, so nothing it
/// left half-changed is used. Refused: a guard that wakes as the thread unwinds and a join of its
/// handle, which need a drop order to say the same.
#[derive(Debug)]
pub(crate) struct OffFrame<T>(Receiver<Caught<T>>);

impl<T: Send + 'static> OffFrame<T> {
    pub(crate) fn spawn(name: &str, wake: Wake, body: impl FnOnce() -> T + Send + 'static) -> Self {
        let (post, landed) = mpsc::channel();
        thread::spawn(name, move || {
            // Whoever asked may have stopped waiting.
            post.send(panic::catch_unwind(AssertUnwindSafe(body))).ok();
            drop(post);
            wake();
        });
        Self(landed)
    }

    /// The value, once.
    ///
    /// # Panics
    /// With the thread's own panic.
    pub(crate) fn poll(&self) -> Option<T> {
        let value = self.0.try_recv().ok()?;
        Some(value.unwrap_or_else(|panicked| panic::resume_unwind(panicked)))
    }

    /// Wait for what [`Self::poll`] has not taken; `None` when it has.
    pub(crate) fn wait(&self) -> Option<Caught<T>> {
        self.0.recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};
    use std::time::Duration;

    use crate::core::off_frame::OffFrame;
    use crate::core::wake;

    #[test]
    fn a_value_and_a_panic_wake_the_host_and_are_taken_once() {
        // The bound is for a hang alone.
        let patience = Duration::from_secs(10);
        let (wake, woken) = wake::test_internals::channel();
        let seven = OffFrame::spawn("off-frame", wake, || 7);
        woken.recv_timeout(patience).unwrap();
        assert_eq!(seven.poll(), Some(7));
        assert_eq!(seven.poll(), None);
        assert!(seven.wait().is_none());

        let (wake, woken) = wake::test_internals::channel();
        let panics: OffFrame<i32> = OffFrame::spawn("off-frame", wake, || panic!("in the body"));
        woken.recv_timeout(patience).unwrap();
        let payload = panic::catch_unwind(AssertUnwindSafe(|| panics.poll())).unwrap_err();
        assert_eq!(payload.downcast_ref(), Some(&"in the body"));
        assert!(panics.wait().is_none());

        let waited = OffFrame::spawn("off-frame", wake::internals::noop(), || 9);
        assert_eq!(waited.wait().unwrap().unwrap(), 9);
        assert_eq!(waited.poll(), None);
    }
}
