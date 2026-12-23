//! [`MosaicPreparation`]: what a mosaic light goes through before its stars are detected.

use std::path::Path;

use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;
use crate::calibration::cosmic_ray::cosmic_ray_detector::CosmicRayDetector;
use crate::error::Cancelled;
use crate::frame_store::storage_tier::StorageTier;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::ingest::file_set::Loaded;
use crate::ingest::parked_image::ParkedImage;
use crate::io::load_ctx::LoadCtx;
use crate::noise::mosaic_noise_measure::MosaicNoiseMeasure;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::group_masters::GroupMasters;
use crate::pipeline::prepared_light::PreparedLight;

#[derive(Debug)]
pub(super) struct MosaicPreparation<'a> {
    pub(super) masters: GroupMasters<'a>,
    pub(super) cosmic_ray: Option<&'a CosmicRayConfig>,
}

/// Where a mosaic light came from and what its preparation works with: its place among the run's,
/// the path it is named by, the decode policy and cancel token, the worker's cosmic-ray detector,
/// and the tier its mosaic waits in for a drizzle, `None` when the run makes none.
#[derive(Debug)]
pub(super) struct MosaicLight<'a> {
    pub(super) idx: usize,
    pub(super) path: &'a Path,
    pub(super) ctx: &'a LoadCtx,
    pub(super) cosmic_ray: &'a mut CosmicRayDetector,
    pub(super) drizzled: Option<&'a StorageTier>,
}

impl MosaicPreparation<'_> {
    /// `cfa`, the light decoded from `light.path`, calibrated by its masters, cleaned of cosmic
    /// rays when asked, and demosaiced, its mosaic kept beside it for a drizzle. A mono sensor's
    /// light is linear as it is, and keeps none.
    pub(super) fn prepare(
        &self,
        mut cfa: CfaImage,
        light: MosaicLight<'_>,
    ) -> Result<PreparedLight, AlignStackError> {
        let MosaicLight {
            idx,
            path,
            ctx,
            cosmic_ray: detector,
            drizzled,
        } = light;
        let outcome = self.masters.of(idx).calibrate(&mut cfa).map_err(|source| {
            AlignStackError::Calibration {
                path: path.to_path_buf(),
                source: Box::new(source),
            }
        })?;
        if let Some(cosmic_ray) = self.cosmic_ray {
            let removed = detector.reject(&mut cfa, cosmic_ray).map_err(|source| {
                AlignStackError::CosmicRay {
                    path: path.to_path_buf(),
                    source,
                }
            })?;
            tracing::info!(removed, "rejected cosmic rays");
        }
        let noise = MosaicNoiseMeasure::of(&cfa).map(MosaicNoiseMeasure::measure);
        let mosaic = drizzled
            .filter(|_| cfa.sensor_pattern().and_then(CfaType::mosaic).is_some())
            .map(|tier| ParkedImage::copied(tier, &cfa))
            .transpose()?;
        let image = cfa
            .demosaic(ctx.decode.xtrans_passes, noise, &ctx.cancel)
            .map_err(|Cancelled| AlignStackError::Cancelled)?;
        Ok(PreparedLight {
            loaded: Loaded { image, kept: None },
            calibration: Some(outcome),
            mosaic,
        })
    }
}
