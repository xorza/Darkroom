//! [`MasterStack`]: one calibration role's raw CFA frames, stacked into its master.

use std::path::Path;

use crate::calibration::error::MasterStackError;
use crate::calibration::master_role::MasterRole;
use crate::calibration::master_subtraction::MasterSubtraction;
use crate::calibration::subtractor::Subtractor;
use crate::combine::frame_cache::FrameCache;
use crate::combine::frame_cache::frame_step::SteppedPaths;
use crate::combine::stack_config::StackConfig;
use crate::frame::capture_conditions::CaptureConditions;
use crate::image::cfa::cfa_image::CfaImage;
use crate::ingest::frame_origin::FrameOrigin;
use crate::ingest::ingest_config::IngestConfig;
use crate::ingest::ingest_run::IngestRun;
use crate::progress::progress_monitor::ProgressMonitor;
use crate::stack_product::quality_planes::QualityPlanes;

/// One calibration role's raw CFA frames, to stack into a single master under `config` (the
/// role's preset is [`MasterRole::stack_config`]), read as `ingest` says.
/// [`CalibrationMasters::build`](crate::CalibrationMasters::build) stacks every role this way.
///
/// `subtract` is taken from every frame, in order, before its statistics and the combine, and each
/// frame's record of what calibration removed takes what each subtractor still held: flats take
/// their bias and their flat-dark's dark signal this way, so the multiplicative normalization
/// scales each flat's own signal. Scaling a flat that still holds its offset `b` and subtracting
/// the offset from the master afterwards leaves `b·(mean gain − 1)`, a vignetting residual of a
/// few percent, as PixInsight and Siril avoid by calibrating each flat first. A subtractor holding
/// dark signal is matched to each frame's exposure and temperature as a dark is to a light.
///
/// The master states the exposure and temperature its frames share. The frames of a dark or a
/// flat-dark have to share them: its signal is one exposure's at one temperature.
#[derive(Debug)]
pub(crate) struct MasterStack<'a, P> {
    pub(crate) paths: &'a [P],
    pub(crate) role: MasterRole,
    pub(crate) config: StackConfig,
    pub(crate) ingest: &'a IngestConfig,
    pub(crate) subtract: &'a [Subtractor<'a>],
}

impl<P: AsRef<Path>> MasterStack<'_, P> {
    /// The master, or `None` when there are no `paths`.
    ///
    /// # Errors
    ///
    /// A [`MasterStackError`]: the subtractor does not fit the role, a frame does not fit the
    /// subtractor, a dark's frames disagree on their exposure, or the stack itself fails. Frames
    /// that disagree on their sensor temperature stack, warned of, into a master that states none.
    pub(crate) fn run(
        self,
        monitor: ProgressMonitor,
    ) -> Result<Option<CfaImage>, MasterStackError> {
        let Self {
            paths,
            role,
            config,
            ingest,
            subtract,
        } = self;
        // `None` rather than `StackError::NoFrames`: an absent role is normal, and
        // `combine_cached` cannot decide that.
        if paths.is_empty() {
            return Ok(None);
        }
        let subtraction = MasterSubtraction::new(role, subtract)?;
        let run = IngestRun::new(ingest, monitor);
        // A master is mosaic data for the calibration stage, not a science product: ancillary
        // planes would be allocated and written per pixel for nothing.
        let config = StackConfig {
            quality: QualityPlanes::IMAGE_ONLY,
            ..config
        };
        let product = config.combine_cached(FrameOrigin::Files, paths.len(), || {
            let cache = FrameCache::from_cfa_paths::<_, _, MasterStackError>(
                SteppedPaths {
                    paths,
                    step: &subtraction,
                },
                config.planned(),
                run,
            )?;
            let conditions = cache
                .frames
                .iter()
                .map(|frame| frame.admitted.facts.conditions);
            CaptureConditions::check_settings(conditions.clone())
                .map_err(|source| MasterStackError::Conditions { role, source })?;
            if role.is_dark() {
                CaptureConditions::check_exposures(conditions.clone())
                    .map_err(|source| MasterStackError::Conditions { role, source })?;
                if let Some(disagreement) = CaptureConditions::temperature_disagreement(conditions)
                {
                    tracing::warn!(
                        %role,
                        %disagreement,
                        "the frames of the master disagree on their sensor temperature; it states \
                         none"
                    );
                }
            }
            Ok::<_, MasterStackError>(cache)
        })?;

        Ok(Some(product.into_cfa_master()))
    }
}
