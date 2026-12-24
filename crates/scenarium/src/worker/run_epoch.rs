//! [`RunEpoch`]: the count of the takes a worker has answered, which paces its event sources.

use tokio::sync::watch;

/// The takes a worker has answered: a batch run, or a wake a cancel left nothing in. An event
/// source fires, then waits for the count to move, so it fires at most once per take however fast
/// its stream yields. `watch`, as only the last count matters.
#[derive(Debug)]
pub(crate) struct RunEpoch(watch::Sender<u64>);

impl Default for RunEpoch {
    fn default() -> Self {
        Self(watch::Sender::new(0))
    }
}

impl RunEpoch {
    pub(crate) fn advance(&self) {
        self.0.send_modify(|count| *count = count.wrapping_add(1));
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.0.subscribe()
    }
}
