//! [`Wake`]: how work off the frame has the window take in what it finished.

use std::sync::Arc;

/// Wakes the host loop, so the next update takes in what the worker, a file job, the library scan
/// or a conversion of a picture posted. Wired to [`palantir::Waker::wake`], which keeps `core` free
/// of a frontend type. Refused: `palantir::Waker` itself, which puts a GUI type in `core`.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::sync::Arc;

    use crate::core::wake::Wake;

    /// A wake with no host loop behind it, for a fixture or bench that waits for work itself.
    pub(crate) fn noop() -> Wake {
        Arc::new(|| {})
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver};

    use crate::core::wake::Wake;

    /// A wake a test waits for, as the host loop does.
    pub(crate) fn channel() -> (Wake, Receiver<()>) {
        let (sender, woken) = mpsc::channel();
        // A closed channel means the test is over.
        let wake: Wake = Arc::new(move || {
            sender.send(()).ok();
        });
        (wake, woken)
    }
}
