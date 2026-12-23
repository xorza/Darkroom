//! [`LightFiles`]: lights read from files, and what each goes through before its stars are
//! detected.

use imaginarium::PlanarDesc;
use std::path::Path;

use crate::calibration::cosmic_ray;
use crate::calibration::cosmic_ray::cosmic_ray_detector::CosmicRayDetector;
use crate::frame::frame_stats::FrameStats;
use crate::frame_store::run_storage::RunStorage;
use crate::frame_store::storage_tier::StorageTier;
use crate::ingest::file_set::{FileSet, FilesPeek};
use crate::ingest::ingest_run::IngestRun;
use crate::io::decoder::cfa_decoder::CfaDecoder;
use crate::io::decoder::linear_decoder::LinearDecoder;
use crate::io::load_ctx::LoadCtx;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::group_masters::GroupMasters;
use crate::pipeline::light_shape::LightShape;
use crate::pipeline::mosaic_preparation::{MosaicLight, MosaicPreparation};
use crate::pipeline::prepared_light::PreparedLight;

/// Lights read from files, each through what it goes through before its stars are detected, as
/// the decoder that preparation reads them with takes them.
#[derive(Debug)]
pub(super) enum LightFiles<'a> {
    Calibrate {
        files: FileSet<'a, &'a Path, CfaDecoder>,
        mosaic: MosaicPreparation<'a>,
    },
    Linear(FileSet<'a, &'a Path, LinearDecoder>),
}

impl<'a> LightFiles<'a> {
    /// The mosaic lights of `paths`, each through `mosaic`, read through the storage of `run`.
    ///
    /// # Errors
    ///
    /// The decode cache cannot be opened.
    pub(super) fn calibrated(
        paths: &'a [&'a Path],
        mosaic: MosaicPreparation<'a>,
        run: &IngestRun<'_>,
    ) -> Result<Self, AlignStackError> {
        Ok(Self::Calibrate {
            files: FileSet::new(paths, run)?,
            mosaic,
        })
    }

    /// The linear lights of `paths`, each as it decodes, read through the storage of `run`.
    ///
    /// # Errors
    ///
    /// The decode cache cannot be opened.
    pub(super) fn linear(
        paths: &'a [&'a Path],
        run: &IngestRun<'_>,
    ) -> Result<Self, AlignStackError> {
        Ok(Self::Linear(FileSet::new(paths, run)?))
    }

    /// The masters each light is calibrated by, for lights the run calibrates.
    pub(super) const fn masters(&self) -> Option<&GroupMasters<'a>> {
        match self {
            Self::Calibrate { mosaic, .. } => Some(&mosaic.masters),
            Self::Linear(_) => None,
        }
    }

    /// Whether the decode cache keeps every light's planes as they are prepared, so that parking
    /// one writes nothing. It keeps a mosaic's own planes, never the light made of it.
    pub(super) fn keeps_planes(&self) -> bool {
        match self {
            Self::Calibrate { .. } => false,
            Self::Linear(files) => files.storage().kept().is_some(),
        }
    }

    pub(super) const fn len(&self) -> usize {
        match self {
            Self::Calibrate { files, .. } => files.len(),
            Self::Linear(files) => files.len(),
        }
    }

    pub(super) fn storage(&self) -> RunStorage<'_> {
        match self {
            Self::Calibrate { files, .. } => files.storage(),
            Self::Linear(files) => files.storage(),
        }
    }

    /// The run's shape, from a light's header or, for a linear format with none, its decode, which
    /// that light's preparation then takes ([`FileSet::peek`]), with the source gains the lights
    /// share and the bytes the lights the decode cache does not hold yet write to it, a gain each
    /// at the most.
    pub(super) fn shape(&self, run: &IngestRun<'_>) -> Result<LightShape, AlignStackError> {
        let workers = run.budget.workers();
        let (files, mosaic) = match self {
            Self::Calibrate { files, mosaic } => (files, mosaic),
            Self::Linear(files) => {
                let peek = files.peek(&run.ctx)?;
                return Ok(LightShape {
                    stored_sources: self.keeps_planes(),
                    kept_write_bytes: peek.kept_write_bytes(),
                    peeked_bytes: peek.held_bytes,
                    gains_bytes: peek.gains_bytes,
                    ..LightShape::decoded(peek.info, files.len(), workers)
                });
            }
        };
        let peek = files.peek(&run.ctx)?;
        let FilesPeek { idx, info, .. } = peek;
        let size = info.desc.size();
        let cfa_type = info
            .cfa_type
            .expect("a mosaic light's header states its pattern");
        // Refused here, before any light is prepared, when the pass cannot run on this sensor.
        let cosmic_ray = match mosaic.cosmic_ray {
            Some(_) => cosmic_ray::heap_bytes(&cfa_type, size, workers).map_err(|source| {
                AlignStackError::CosmicRay {
                    path: files.path(idx).to_path_buf(),
                    source,
                }
            })?,
            None => 0,
        };
        let desc = PlanarDesc::new(size, cfa_type.color_layout());
        // The decode; the cosmic-ray pass over the mosaic; the demosaic; the statistics, or the
        // detection's noise estimate, beside the demosaiced frame.
        let prepared = info
            .demosaiced(
                info.decoded().beside(cosmic_ray),
                run.ctx.decode.xtrans_passes,
                workers,
            )
            .beside(FrameStats::heap_bytes(desc, None, workers));
        Ok(LightShape {
            count: files.len(),
            desc,
            master: size,
            warps_reference: false,
            prepared,
            held_bytes: 0,
            peeked_bytes: peek.held_bytes,
            gains_bytes: peek.gains_bytes,
            kept_write_bytes: peek.kept_write_bytes(),
            mosaic: cfa_type.mosaic(),
            stored_sources: false,
            drizzle: None,
        })
    }

    /// Load light `idx` and make it ready: a mosaic calibrated by the masters, cleaned of cosmic
    /// rays when asked, and demosaiced, which the decode cache keeps no planes of; a linear image
    /// as it decodes, with its planes where the cache keeps them. A mosaic waits in the tier of
    /// `drizzled` too, where the run drizzles it.
    pub(super) fn prepare(
        &self,
        idx: usize,
        ctx: &LoadCtx,
        cosmic_ray: &mut CosmicRayDetector,
        drizzled: Option<&StorageTier>,
    ) -> Result<PreparedLight, AlignStackError> {
        match self {
            Self::Calibrate { files, mosaic } => mosaic.prepare(
                files.decode(idx, ctx)?.image,
                MosaicLight {
                    idx,
                    path: files.path(idx),
                    ctx,
                    cosmic_ray,
                    drizzled,
                },
            ),
            Self::Linear(files) => Ok(PreparedLight::read(files.decode(idx, ctx)?)),
        }
    }
}
