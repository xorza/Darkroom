use std::sync::{Arc, Mutex, MutexGuard};

use common::MutexExt;

use crate::runtime::any_state::AnyState;

#[derive(Debug, Clone, Default)]
pub struct SharedAnyState {
    inner: Arc<Mutex<AnyState>>,
}

impl SharedAnyState {
    /// The state, locked. The guard is not `Send`, so a lambda that holds it across an `.await`
    /// fails the `Send` bound of its future: a std `Mutex`, as the tokio docs prefer where no
    /// guard crosses an `.await`, where the async one let that compile and hang a run on it.
    pub fn lock(&self) -> MutexGuard<'_, AnyState> {
        self.inner.lock_unpoisoned()
    }
}
