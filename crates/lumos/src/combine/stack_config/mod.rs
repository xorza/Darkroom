//! Stacking configuration: how the samples at a pixel combine ([`Combine`]), and the policy a
//! frame set's role asks for around it ([`StackConfig`]).

pub(crate) mod combine;
pub(crate) mod small_n;
pub(crate) mod trail_growth;
pub(crate) mod weighting;

use std::convert::Infallible;
use std::path::Path;

use crate::combine::combiner::Combiner;
use crate::combine::error::StackError;
use crate::combine::normalization::Normalization;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stack_frame::StackFrame;
use crate::combine::stored_set::StoredSet;
use crate::ingest::ingest_config::IngestConfig;
use crate::ingest::ingest_run::IngestRun;
use crate::io::decoder::linear_decoder::LinearDecoder;
use crate::progress::progress_monitor::ProgressMonitor;
use crate::stack_product::StackProduct;
use crate::stack_product::quality_planes::QualityPlanes;

/// Configuration for stacking a set of frames: how each pixel combines, and the normalization,
/// weighting and output planes the set's role asks for.
///
/// There is no default: the policy depends on what the frames are, so every configuration starts
/// from a role preset ([`Self::light`], [`Self::flat`] or [`Self::bias_or_dark`]).
///
/// # Examples
///
/// ```no_run
/// use lumos::{Combine, IngestConfig, ProgressMonitor, Rejection, StackConfig};
///
/// let paths = ["frame1.fits", "frame2.fits", "frame3.fits"];
/// let ingest = IngestConfig::default();
///
/// // Light frames, as the preset combines them.
/// let result = StackConfig::light().stack_paths(
///     &paths,
///     &ingest,
///     ProgressMonitor::unattended(),
/// )?;
///
/// // Light frames by another method, normalized and weighted as lights still.
/// let config = StackConfig {
///     combine: Combine::winsorized(3.0),
///     ..StackConfig::light()
/// };
/// let result = config.stack_paths(
///     &paths,
///     &ingest,
///     ProgressMonitor::unattended(),
/// )?;
/// # Ok::<(), lumos::StackError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackConfig {
    pub combine: Combine,
    pub weighting: Weighting,
    pub normalization: Normalization,
    /// Which ancillary per-pixel planes the combine produces. Each is a full image-sized
    /// allocation, so a caller that discards them should say so.
    pub quality: QualityPlanes,
    /// The fewest samples a pixel keeps when the combine leaves samples out, at least 1. A flagged
    /// sample (saturated, repaired, cosmic ray, defect, flat floor) is left out only while this
    /// many unflagged samples remain at its pixel. Rejection never leaves fewer: a pass that would
    /// keep fewer keeps this many nearest its centre, and a trim drops less at both ends.
    /// PixInsight keeps 3, Siril 4.
    pub min_survivors: usize,
}

/// [`StackConfig::min_survivors`] by default, as PixInsight's `ImageIntegration`.
pub(super) const DEFAULT_MIN_SURVIVORS: usize = 3;

impl StackConfig {
    /// The σ the light preset clips at.
    pub const LIGHT_SIGMA: f32 = 3.0;

    /// Preset for light frames: σ-clip at [`Self::LIGHT_SIGMA`], global normalization, noise
    /// weighting. Frames of one field differ in sky level and transparency, so lights are put on
    /// one scale and weighted by their noise, as Siril, PixInsight and DSS do.
    pub const fn light() -> Self {
        Self {
            combine: Combine::sigma_clip(Self::LIGHT_SIGMA),
            weighting: Weighting::Noise,
            normalization: Normalization::Global,
            quality: QualityPlanes::STANDARD,
            min_survivors: DEFAULT_MIN_SURVIVORS,
        }
    }

    /// Preset for bias and dark frames: Winsorized σ=3.0, no normalization, equal weights. Both
    /// measure a level every frame shares, so there is nothing to normalize.
    pub const fn bias_or_dark() -> Self {
        Self {
            combine: Combine::winsorized(3.0),
            weighting: Weighting::Equal,
            normalization: Normalization::None,
            quality: QualityPlanes::STANDARD,
            min_survivors: DEFAULT_MIN_SURVIVORS,
        }
    }

    /// Preset for flat frames: Winsorized σ=3.0, multiplicative normalization, equal weights. The
    /// method is the bias-or-dark preset's, which clips few frames too, where a median has up to
    /// π/2 of the mean's variance.
    pub const fn flat() -> Self {
        Self {
            combine: Combine::winsorized(3.0),
            weighting: Weighting::Equal,
            normalization: Normalization::Multiplicative,
            quality: QualityPlanes::STANDARD,
            min_survivors: DEFAULT_MIN_SURVIVORS,
        }
    }

    /// Stack images from disk into a single result. To stack frames already in memory, use
    /// [`Self::stack_images`].
    ///
    /// Returns a [`StackProduct`] whose coverage is the fraction of frames with geometric support
    /// at each pixel. Its per-channel weight map describes the surviving samples;
    /// `inverse_variance` is present for mean output and absent for median output.
    ///
    /// # Errors
    ///
    /// No paths, an invalid configuration, a failed load, mismatched sizes, a non-finite
    /// decoded sample, or a failed cache directory creation for disk-backed storage.
    ///
    /// # Examples
    ///
    /// Pass [`ProgressMonitor::unattended()`] when you neither follow nor cancel the run.
    ///
    /// ```no_run
    /// use lumos::{Combine, IngestConfig, ProgressMonitor, StackConfig};
    ///
    /// let paths = ["frame1.fits", "frame2.fits", "frame3.fits"];
    /// let ingest = IngestConfig::default();
    /// let config = StackConfig::light();
    /// let result = config.stack_paths(
    ///     &paths,
    ///     &ingest,
    ///     ProgressMonitor::unattended(),
    /// )?;
    /// let median = StackConfig {
    ///     combine: Combine::Median,
    ///     ..StackConfig::light()
    /// };
    /// let result = median.stack_paths(
    ///     &paths,
    ///     &ingest,
    ///     ProgressMonitor::unattended(),
    /// )?;
    /// # Ok::<(), lumos::StackError>(())
    /// ```
    pub fn stack_paths<P: AsRef<Path>>(
        &self,
        paths: &[P],
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<StackProduct, StackError> {
        let combiner = self.begin(paths.len())?;
        let paths: Vec<&Path> = paths.iter().map(AsRef::as_ref).collect();
        let set = StoredSet::load::<LinearDecoder, Infallible, StackError>(
            &paths,
            None,
            combiner.planned(),
            IngestRun::new(ingest, monitor),
        )?;
        Ok(combiner.combine(set)?.product)
    }

    /// Stack frames already held in memory into a single result, consuming them. Pass
    /// [`ProgressMonitor::unattended()`] when you neither follow nor cancel the run.
    ///
    /// Each [`StackFrame`] may carry per-pixel `coverage` and `confidence`. Coverage gates
    /// inclusion; confidence divides the sample's noise variance, for rejection and the variance
    /// plane, and does not weight the mean. Frames without either plane use full support and unit
    /// confidence. Plain `LinearImage`s convert via `.into()` and [`StackFrame::registered`]
    /// converts a source image plus its [`WarpResult`](crate::registration::resample::WarpResult)
    /// without remeasuring noise after interpolation.
    ///
    /// Returns an error when the configuration is invalid, an image contains a non-finite sample,
    /// image/quality-plane sizes differ, or normalization is requested for registered frames
    /// with no common valid support.
    pub fn stack_images(
        &self,
        frames: Vec<StackFrame>,
        monitor: ProgressMonitor,
    ) -> Result<StackProduct, StackError> {
        let combiner = self.begin(frames.len())?;
        let set = StoredSet::of_images(frames, monitor)?;
        Ok(combiner.combine(set)?.product)
    }

    /// The gate of every combine: the checked configuration of one of `frame_count` frames, before
    /// any frame is read.
    ///
    /// # Errors
    ///
    /// [`StackError::NoFrames`], or a parameter [`Combiner::checked`] refuses.
    pub(crate) fn begin(self, frame_count: usize) -> Result<Combiner, StackError> {
        if frame_count == 0 {
            return Err(StackError::NoFrames);
        }
        Ok(Combiner::checked(self)?)
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::combine::error::StackError;
    use crate::combine::normalization::Normalization;
    use crate::combine::stack_config::StackConfig;
    use crate::combine::stack_config::combine::Combine;
    use crate::combine::stack_config::weighting::Weighting;
    use crate::combine::stack_frame::StackFrame;
    use crate::progress::progress_monitor::ProgressMonitor;
    use crate::stack_product::StackProduct;

    impl StackConfig {
        /// `combine` of equal frames as they are: no weights, no normalization.
        pub(crate) fn plain(combine: Combine) -> Self {
            Self {
                combine,
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..Self::light()
            }
        }
    }

    /// `frames` stacked under `config`, unattended.
    pub(crate) fn combine(
        frames: Vec<StackFrame>,
        config: &StackConfig,
    ) -> Result<StackProduct, StackError> {
        config.stack_images(frames, ProgressMonitor::unattended())
    }
}

#[cfg(test)]
mod tests;
