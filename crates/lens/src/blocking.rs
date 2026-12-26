//! A node's op on the blocking pool, its failure as the node's.

use std::error;

use common::{CancelToken, task};
use scenarium::{InvokeError, InvokeResult};

/// `op` on the blocking pool.
pub(crate) async fn run<R, E, F>(op: F) -> InvokeResult<R>
where
    F: FnOnce() -> Result<R, E> + Send + 'static,
    E: error::Error + Send + Sync + 'static,
    R: Send + 'static,
{
    task::run_blocking(op)
        .await
        .map_err(|task::Shutdown| InvokeError::Cancelled)?
        .map_err(InvokeError::external)
}

pub(crate) async fn run_cancellable<T, E, F>(cancel: CancelToken, op: F) -> InvokeResult<T>
where
    E: error::Error + Send + Sync + 'static,
    F: FnOnce(CancelToken) -> Result<T, E> + Send + 'static,
    T: Send + 'static,
{
    let cancel_for_op = cancel.clone();
    match task::run_blocking(move || op(cancel_for_op))
        .await
        .map_err(|task::Shutdown| InvokeError::Cancelled)?
    {
        Ok(value) => Ok(value),
        Err(_) if cancel.is_cancelled() => Err(InvokeError::Cancelled),
        Err(error) => Err(InvokeError::external(error)),
    }
}
