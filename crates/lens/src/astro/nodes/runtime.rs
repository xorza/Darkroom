//! Shared blocking-runtime adapters for astro node implementations.

use common::{CancelToken, task};
use lumos::{LinearImage, OpError, ProgressCallback, StackingStage};
use scenarium::{DynamicValue, InvokeError, InvokeResult, NodeStep, StepReporter};

use crate::image::Image;
use std::error;

/// An in-place `lumos` op over the planes of the required image at input 0, on the blocking pool,
/// handing back the result.
pub(crate) async fn run_frame_op<F>(value: DynamicValue, op: F) -> InvokeResult<DynamicValue>
where
    F: FnOnce(&mut LinearImage) -> Result<(), OpError> + Send + 'static,
{
    let mut planar = take_planes(value)?;
    run_blocking_op(move || {
        op(&mut planar)?;
        Ok::<_, OpError>(DynamicValue::from_custom(Image::from(planar)))
    })
    .await
}

/// The planes of the required image at input 0.
pub(crate) fn take_planes(value: DynamicValue) -> InvokeResult<LinearImage> {
    Image::take_planar(value)
        .map_err(|error| InvokeError::invalid_input(0, "an image with no side past 2^30 px", error))
}

/// `op` on the blocking pool.
pub(crate) async fn run_blocking_op<R, E, F>(op: F) -> InvokeResult<R>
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

/// A lumos run's progress as its node's steps, each under the name of its stage.
pub(crate) fn step_progress(steps: StepReporter) -> ProgressCallback {
    ProgressCallback::new(move |progress| {
        steps.report(NodeStep {
            label: match progress.stage {
                StackingStage::Preparing => "Preparing",
                StackingStage::Registering => "Registering",
                StackingStage::Loading => "Loading",
                StackingStage::Combining => "Combining",
                StackingStage::Drizzling => "Drizzling",
            },
            done: progress.cur,
            total: progress.total,
        });
    })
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
