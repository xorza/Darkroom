//! What the astro nodes share to run a lumos op.

use lumos::{Combine, Fallback, LinearImage, OpError, ProgressCallback, StackingStage};
use scenarium::{DynamicValue, InvokeError, InvokeResult, NodeStep, StepReporter};

use crate::blocking;
use crate::image::Image;

/// An in-place `lumos` op over the planes of the required image at input 0, on the blocking pool,
/// handing back the result.
pub(crate) async fn run_frame_op<F>(value: DynamicValue, op: F) -> InvokeResult<DynamicValue>
where
    F: FnOnce(&mut LinearImage) -> Result<(), OpError> + Send + 'static,
{
    let mut planar = take_planes(0, value)?;
    blocking::run(move || {
        op(&mut planar)?;
        Ok::<_, OpError>(DynamicValue::from_custom(Image::from(planar)))
    })
    .await
}

/// The planes of the image `value`, from input `idx`.
pub(crate) fn take_planes(idx: usize, value: DynamicValue) -> InvokeResult<LinearImage> {
    let desc = value.required_custom::<Image>().desc();
    Image::take_planar(value).map_err(|_refused| {
        InvokeError::invalid_input(idx, "an image with no side past 2^30 px", desc.to_string())
    })
}

/// The warning of a stack of `count` `what` under `combine`, when they are too few for its
/// rejection at every pixel. A larger stack whose thin edges alone fall back has none.
pub(crate) fn fallback_warning(what: &str, combine: &Combine, count: usize) -> Option<String> {
    let Combine::RejectedMean {
        small_n: Some(small_n),
        ..
    } = combine
    else {
        return None;
    };
    small_n.falls_back(count).then(|| {
        let combined = match small_n.fallback {
            Fallback::Median => "median, or their mean where two or fewer reached",
            Fallback::Mean => "mean",
        };
        format!("Too few {what} to reject outliers: the stack is their {combined}.")
    })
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

#[cfg(test)]
mod tests {
    use lumos::{Combine, Fallback, Rejection, SmallN};

    use crate::astro::nodes::runtime::fallback_warning;

    /// Sigma clipping needs 5, Winsorized 4; a combine that rejects nothing, or has no fallback,
    /// is what was asked for at any count.
    #[test]
    fn a_stack_too_short_for_its_rejection_is_told() {
        let median = "Too few lights to reject outliers: the stack is their median, or their mean \
                      where two or fewer reached.";
        let warning = |combine: Combine, count| fallback_warning("lights", &combine, count);
        let sigma_clip = Combine::sigma_clip(3.0);
        assert_eq!(warning(sigma_clip, 3).as_deref(), Some(median));
        assert_eq!(warning(sigma_clip, 4).as_deref(), Some(median));
        assert_eq!(warning(sigma_clip, 5), None);
        assert_eq!(
            warning(Combine::winsorized(3.0), 3).as_deref(),
            Some(median)
        );
        assert_eq!(warning(Combine::winsorized(3.0), 4), None);
        assert_eq!(warning(Combine::Median, 1), None);
        assert_eq!(warning(Combine::Mean, 1), None);

        let rejection = Rejection::sigma_clip(3.0);
        let small_n = |small_n| Combine::RejectedMean {
            rejection,
            small_n,
            trails: None,
        };
        assert_eq!(warning(small_n(None), 1), None);
        assert_eq!(
            warning(
                small_n(Some(SmallN {
                    min_frames: 5,
                    fallback: Fallback::Mean
                })),
                4
            )
            .as_deref(),
            Some("Too few lights to reject outliers: the stack is their mean.")
        );
    }
}
