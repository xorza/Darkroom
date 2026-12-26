//! Errors the image ops report from their `apply` boundary.

#[cfg(feature = "ml")]
use crate::error::Cancelled;
use crate::error::InvalidConfigField;
#[cfg(feature = "ml")]
use crate::image_ops::ml::backend::WINDOW;
use crate::image_ops::stretch::AutoStretch;
#[cfg(feature = "ml")]
use common::USize2;

/// Why a display/processing op failed.
#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("invalid config")]
    Config(#[from] InvalidConfigField),
    /// The background surface's design matrix lacks independent information: the sample tiles do
    /// not span the image in both directions.
    #[error("the background surface fit is rank deficient: rank {rank}, requires {required_rank}")]
    RankDeficient { rank: usize, required_rank: usize },
    /// A background fit of `degree` has more terms, `(d + 1)(d + 2)/2`, than the image has sample
    /// tiles.
    #[error(
        "a degree-{degree} background needs {} sample tiles, and the image gives {samples}",
        (degree + 1) * (degree + 2) / 2
    )]
    TooFewSamples { samples: usize, degree: usize },
    /// A background division met a model whose mean is not positive.
    #[error("background division needs a positive model mean, got {mean}")]
    NonPositiveBg { mean: f64 },
    /// The image holds fills (`NO_DATA`) where an op measures it: at every pixel, or at over half of
    /// each tile for an op that measures by tiles.
    #[error("the image holds no data to measure: its pixels are fills")]
    NoData,
    /// A color image was to take its camera's white balance, and its header states none.
    #[error("the image states no camera white balance")]
    NoCameraBalance,
    /// Every pixel an auto stretch measured holds `value`, a color image's the mean of its channels'
    /// own, so there is no background to tell from the rest.
    #[error("the measured pixels all hold one value, {value}, and show no background to stretch")]
    Flat { value: f32 },
    /// An auto stretch cannot map the measured background onto its target: the median sits at or
    /// below zero or at white, or the curve's range does not reach the target from it.
    #[error("{method} cannot map a background median of {median} to the target {target}")]
    UnreachableBg {
        method: AutoStretch,
        median: f32,
        target: f32,
    },
}

#[cfg(feature = "ml")]
/// Why an ML filter failed.
#[derive(Debug, thiserror::Error)]
pub enum MlError {
    #[error("image must be at least {WINDOW}×{WINDOW}, got {}×{}", .0.width, .0.height)]
    TooSmall(USize2),
    #[error("ONNX model error")]
    Model(#[from] ort::Error),
    #[error(
        "model output has {len} values, expected {} (NHWC [1,{WINDOW},{WINDOW},3])",
        WINDOW * WINDOW * 3
    )]
    OutputLen { len: usize },
    /// The run's cancel token was set; the output holds part of a blend.
    #[error("cancelled")]
    Cancelled,
}

#[cfg(feature = "ml")]
impl From<Cancelled> for MlError {
    fn from(Cancelled: Cancelled) -> Self {
        Self::Cancelled
    }
}
