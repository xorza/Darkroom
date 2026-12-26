//! [`AlignStackConfig`]: the configuration of a registered stack, and its entries.

use std::path::Path;

use imaginarium::ChannelLayout;

use crate::combine::combiner::Combiner;
use crate::combine::stack_config::StackConfig;
use crate::drizzle::checked_drizzle::CheckedDrizzle;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::image::frame_desc;
use crate::image::linear_image::LinearImage;
use crate::ingest::ingest_config::IngestConfig;
use crate::ingest::ingest_run::IngestRun;
use crate::pipeline::align_stack_result::AlignStackResult;
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::calibrated_lights::CalibratedLights;
use crate::pipeline::error::{AlignStackConfigError, AlignStackError};
use crate::pipeline::frame_filter::FrameFilter;
use crate::pipeline::framing::Framing;
use crate::pipeline::light_files::LightFiles;
use crate::pipeline::light_source::LightSource;
use crate::pipeline::mosaic_preparation::MosaicPreparation;
use crate::pipeline::reference::Reference;
use crate::progress::progress_monitor::ProgressMonitor;
use crate::registration::registrar::Registrar;
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::resample::warp_config::WarpConfig;
use crate::star_detection::star_detection_config::StarDetectionConfig;

#[derive(Debug, Clone, PartialEq)]
pub struct AlignStackConfig {
    pub detection: StarDetectionConfig,
    pub registration: RegistrationConfig,
    pub warp: WarpConfig,
    /// How the registered lights combine: [`StackConfig::light`] by default.
    pub stack: StackConfig,
    /// How the registered lights drizzle after their stack, a mosaic light each photosite into the
    /// channel of its color alone; `None` for the stack alone, the default. It takes each light at
    /// the scale and the weight the stack gave it, and is
    /// [`AlignStackResult::drizzled`], with the planes `stack` asks for.
    pub drizzle: Option<DrizzleConfig>,
    pub reference: Reference,
    /// Which part of the sky the master shows: the reference's own frame by default.
    pub framing: Framing,
    /// The lights to leave out as worse than the others, before any registers; `None`, the default,
    /// for none.
    pub filter: Option<FrameFilter>,
}

impl Default for AlignStackConfig {
    fn default() -> Self {
        Self {
            detection: StarDetectionConfig::default(),
            registration: RegistrationConfig::default(),
            warp: WarpConfig::default(),
            stack: StackConfig::light(),
            drizzle: None,
            reference: Reference::default(),
            framing: Framing::default(),
            filter: None,
        }
    }
}

impl AlignStackConfig {
    /// Detect → register → warp → stack a set of light frames into one aligned, combined image.
    ///
    /// Every other frame is aligned to the reference, which is stacked unwarped unless the run has
    /// an anchor or another framing. Frames that fail to register (too few stars, RANSAC failure,
    /// accuracy gate) or that the filter leaves out are listed in [`AlignStackResult::dropped`]; a
    /// single input frame is its own "stack".
    ///
    /// Every light must share the first one's size and hold only finite samples; each is
    /// checked before its stars are detected, so a bad input is reported as one instead of
    /// surfacing from the combine after a warp has spread it.
    ///
    /// The frames arrive decoded and resident, but the warped outputs are a second full set, and
    /// those spill to the frame store when they would not fit alongside the inputs. For camera RAW,
    /// use [`Self::calibrate_align_stack_paths`], which tiers the decode as well.
    pub fn align_stack_images(
        &self,
        lights: Vec<LinearImage>,
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<AlignStackResult, AlignStackError> {
        self.begin(lights.len(), ingest, monitor)?
            .stack(LightSource::Held(lights))
    }

    /// Detect → register → warp → stack calibrated linear lights read from files: FITS or
    /// floating-point TIFF, as [`LoadCtx::linear`](crate::LoadCtx::linear) reads them (the output
    /// of Siril or PixInsight, for one).
    ///
    /// [`Self::align_stack_images`] for frames on disk: each light is decoded on a worker, checked,
    /// and its stars detected, and when the set would not fit the memory it plans against, parked
    /// and warped through the frame store as [`Self::calibrate_align_stack_paths`] parks its
    /// lights, so peak RAM stays flat in the frame count. With [`Reference::Idx`], the reference's
    /// framing and no filter, each light goes through one pass, written once.
    pub fn align_stack_paths<P: AsRef<Path>>(
        &self,
        light_paths: &[P],
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<AlignStackResult, AlignStackError> {
        let light_paths: Vec<&Path> = light_paths.iter().map(AsRef::as_ref).collect();
        let run = self.begin(light_paths.len(), ingest, monitor)?;
        let files = LightFiles::linear(&light_paths, &run.ingest)?;
        run.stack(LightSource::Files(Box::new(files)))
            .map_err(|error| error.with_paths(&light_paths))
    }

    /// Calibrate, align, and stack camera-RAW or mosaic-FITS light frames end to end.
    ///
    /// Each light is loaded as a `CfaImage`, calibrated by its group's masters, demosaiced and
    /// detected, then registered, warped and combined. A frame that fails to **load** is a hard
    /// error; one that fails to **register** is dropped and reported in
    /// [`AlignStackResult::dropped`].
    ///
    /// With [`Reference::Idx`], the reference's framing and no filter, the reference is prepared
    /// first, and each other light then goes through its preparation, registration and warp in one
    /// pass, written once. Otherwise every light is prepared and detected first, since the
    /// reference, the frame or the lights to leave out are found among them, and parked until it
    /// registers.
    ///
    /// The sensor geometry is peeked from the first frame's header without a decode, so the memory
    /// tier is chosen before any pixels are read. When the frame set plus its per-frame scratch
    /// won't fit the budget, every parked and warped frame goes through the frame store's memory
    /// maps and peak RAM stays flat in the frame count.
    ///
    /// For lights already calibrated, call [`Self::align_stack_paths`], or
    /// [`Self::align_stack_images`] for frames already decoded.
    pub fn calibrate_align_stack_paths<P: AsRef<Path>>(
        &self,
        lights: CalibratedLights<'_, P>,
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<AlignStackResult, AlignStackError> {
        let CalibratedLights { groups, cosmic_ray } = lights;
        if let Some(cosmic_ray) = cosmic_ray {
            cosmic_ray
                .validate()
                .map_err(AlignStackConfigError::CosmicRay)?;
        }
        let light_paths: Vec<&Path> = groups
            .iter()
            .flat_map(|group| group.paths)
            .map(AsRef::as_ref)
            .collect();
        let run = self.begin(light_paths.len(), ingest, monitor)?;
        let mosaic = MosaicPreparation {
            masters: groups
                .iter()
                .map(|group| (group.paths.len(), group.masters))
                .collect(),
            cosmic_ray,
        };
        let files = LightFiles::calibrated(&light_paths, mosaic, &run.ingest)?;
        run.stack(LightSource::Files(Box::new(files)))
            .map_err(|error| error.with_paths(&light_paths))
    }

    /// A registered stack of `count` lights under this configuration, taking its memory reading and
    /// decode policy from `ingest`, and its progress and cancel token from `monitor`. Every later
    /// stage takes the configuration as checked here, so a failure past it is the data's.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::NoFrames`], or a stage's configuration out of its range.
    pub(super) fn begin<'a>(
        &'a self,
        count: usize,
        ingest: &'a IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<AlignStackRun<'a>, AlignStackError> {
        if count == 0 {
            return Err(AlignStackError::NoFrames);
        }
        self.detection
            .validate()
            .map_err(AlignStackConfigError::Detection)?;
        let drizzle = self
            .drizzle
            .as_ref()
            .map(|drizzle| CheckedDrizzle::checked(drizzle, &self.stack, self.stack.quality))
            .transpose()
            .map_err(AlignStackConfigError::Drizzle)?;
        let combiner = Combiner::checked(StackConfig {
            quality: drizzle
                .as_ref()
                .map_or(self.stack.quality, CheckedDrizzle::combined_planes),
            ..self.stack
        })
        .map_err(AlignStackConfigError::Stack)?;
        match &self.reference {
            &Reference::Idx(idx) if idx >= count => {
                return Err(AlignStackConfigError::ReferenceOutOfRange { idx, count }.into());
            }
            Reference::Anchor(anchor) => {
                frame_desc::checked(anchor.size(), ChannelLayout::Rgb)
                    .map_err(AlignStackConfigError::AnchorSize)?;
            }
            Reference::Auto | Reference::Idx(_) => {}
        }
        if let Some(filter) = &self.filter {
            filter.validate().map_err(AlignStackConfigError::Filter)?;
        }
        let registrar = Registrar::checked(self.registration.clone())
            .map_err(AlignStackConfigError::Registration)?;
        Ok(AlignStackRun {
            config: self,
            registrar,
            combiner,
            drizzle,
            ingest: IngestRun::new(ingest, monitor),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::ingest::ingest_config::IngestConfig;
    use crate::pipeline::align_stack_config::AlignStackConfig;
    use crate::pipeline::error::{AlignStackConfigError, AlignStackError};
    use crate::pipeline::reference::Reference;
    use crate::progress::progress_monitor::ProgressMonitor;

    /// A reference index must lie among the lights, and is checked before any light is decoded: the
    /// path here does not exist, so a decode would have reported a load error instead.
    #[test]
    fn a_reference_index_past_the_lights_is_refused_before_decoding() {
        let config = AlignStackConfig {
            reference: Reference::Idx(1),
            ..AlignStackConfig::default()
        };
        let result = config.align_stack_paths(
            &[Path::new("does-not-exist.fits")],
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        );
        assert!(matches!(
            result,
            Err(AlignStackError::Config(
                AlignStackConfigError::ReferenceOutOfRange { idx: 1, count: 1 }
            ))
        ));
        let ingest = IngestConfig::default();
        assert!(
            config
                .begin(2, &ingest, ProgressMonitor::unattended())
                .is_ok()
        );
    }
}
