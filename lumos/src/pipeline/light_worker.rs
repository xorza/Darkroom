//! [`LightWorker`]: what one slot of a registered run carries from one light to the next.

use crate::calibration::cosmic_ray::cosmic_ray_detector::CosmicRayDetector;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::ingest::frame_intake::FrameIntake;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::prepared_light::PreparedLight;
use crate::registration::resample::WarpResult;
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detector::StarDetector;
use crate::star_detection::star_detector::detection_result::DetectionResult;

/// What one slot of a registered run carries from one light to the next, in either schedule: its
/// star detector's warmed buffers, its cosmic-ray detector's, and the set its lights warp into,
/// so a slot's buffers are faulted in once.
#[derive(Debug)]
pub(super) struct LightWorker {
    detector: StarDetector,
    pub(super) cosmic_ray: CosmicRayDetector,
    pub(super) warped: Option<WarpResult>,
}

impl LightWorker {
    /// One worker for each of `slots` lights in flight, detecting under `detection`, which the run
    /// validated at its start.
    pub(super) fn slots(detection: &StarDetectionConfig, slots: usize) -> Vec<Self> {
        debug_assert!(slots > 0, "a run detects one light at a time at least");
        (0..slots)
            .map(|_| Self {
                detector: StarDetector::new(detection.clone()),
                cosmic_ray: CosmicRayDetector::new(),
                warped: None,
            })
            .collect()
    }

    /// Light `idx`, admitted to the set of `intake` with what a decode cache measured of it, and
    /// its stars.
    pub(super) fn detect(
        &mut self,
        intake: &FrameIntake<'_>,
        idx: usize,
        light: PreparedLight,
    ) -> Result<DetectedLight<Loaded<LinearImage>>, AlignStackError> {
        let PreparedLight {
            loaded,
            calibration,
            mosaic,
        } = light;
        let admitted = intake.admit_measured(idx, &loaded.image, loaded.measured())?;
        let DetectionResult { stars, diagnostics } = self.detector.detect(&loaded.image);
        // The funnel (candidates → deblended → centroided → kept) shows how confidently the light
        // resolved into usable stars.
        tracing::info!(
            light = idx,
            total = intake.frame_count(),
            candidates = diagnostics.candidates_after_filtering,
            deblended = diagnostics.deblended_components,
            measured = diagnostics.stars_after_centroid,
            stars = stars.len(),
            "detected stars"
        );
        Ok(DetectedLight {
            image: loaded,
            stars,
            admitted,
            detection: diagnostics,
            calibration,
            mosaic,
        })
    }
}
