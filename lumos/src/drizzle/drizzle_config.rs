//! [`DrizzleConfig`]: what a drizzle reconstructs onto, with which kernel, and what it leaves out.

use std::path::Path;

use crate::combine::combiner::Combiner;
use crate::combine::error::StackError;
use crate::combine::stack_config::StackConfig;
use crate::config_field::ConfigField;
use crate::drizzle::blot_rejection::BlotRejection;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_run::DrizzleRun;
use crate::drizzle::drizzle_sampling::DrizzleSampling;
use crate::drizzle::error::DrizzleError;
use crate::drizzle::registered_pass::RegisteredPass;
use crate::error::InvalidConfigField;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::linear_image::LinearImage;
use crate::ingest::ingest_config::IngestConfig;
use crate::ingest::ingest_run::IngestRun;
use crate::io::decoder::cfa_decoder::CfaDecoder;
use crate::io::decoder::linear_decoder::LinearDecoder;
use crate::progress::progress_monitor::ProgressMonitor;
use crate::stack_product::StackProduct;
use crate::stack_product::quality_planes::QualityPlanes;

/// A drizzle of frames whose registered stack is made first: warped, normalized, weighted and
/// clipped on one grid. The drizzle then takes each frame at the scale and weight that stack gave
/// it, and holds its pixels to it ([`BlotRejection`]), as DrizzlePac's final drizzle follows its
/// median and blot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrizzleConfig {
    pub sampling: DrizzleSampling,
    pub fill_value: f32,
    /// Fill gate, as a share of the deepest pixel's accumulated weight (0.0-1.0): a pixel holding
    /// less than this fraction of `max(Σwᵢ)` is set to `fill_value`. Not a threshold on
    /// [`StackProduct::coverage`](crate::StackProduct::coverage), which reports the share of
    /// *frames* that reached a pixel; this asks how much signal landed there, which dithering
    /// varies independently of how many frames contributed.
    pub min_weight_fraction: f32,
    /// What is left out against the registered stack. `None` keeps every pixel but a saturated one
    /// another frame measured. A stack by [`Combine::Mean`](crate::Combine::Mean) leaves no
    /// outlier out itself, so no pixel is held to it.
    pub rejection: Option<BlotRejection>,
}

impl Default for DrizzleConfig {
    fn default() -> Self {
        Self {
            sampling: DrizzleSampling::default(),
            fill_value: 0.0,
            min_weight_fraction: 0.1,
            rejection: Some(BlotRejection::default()),
        }
    }
}

impl DrizzleConfig {
    pub(crate) fn validate(&self) -> Result<(), InvalidConfigField> {
        ConfigField::new("fill_value", self.fill_value).finite()?;
        ConfigField::new("min_weight_fraction", self.min_weight_fraction)
            .finite_and("finite and in [0, 1]", |value| (0.0..=1.0).contains(&value))?;
        self.rejection
            .as_ref()
            .map_or(Ok(()), BlotRejection::validate)
    }

    /// Drizzle images from disk with per-frame warps after their stack by `pass`, one input image in
    /// work at a time. To drizzle frames already in memory, use [`Self::drizzle_images`]; for
    /// un-demosaiced sensor frames, [`Self::drizzle_cfa_paths`].
    ///
    /// Returns the drizzled product, its image in the input's surface-brightness units (see
    /// [`DrizzleScale`](crate::DrizzleScale)), with the quality planes `pass.stack` asks for.
    ///
    /// # Errors
    ///
    /// An invalid configuration, missing frames, image loading failures, inconsistent image
    /// dimensions, a non-finite sample, invalid pixel weights, a failed combine, or cancellation.
    pub fn drizzle_paths<P: AsRef<Path>>(
        &self,
        frames: Vec<DrizzleFrame<P>>,
        pass: &RegisteredPass,
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<StackProduct, DrizzleError> {
        self.begin(frames.len(), pass, ingest, monitor)?
            .drizzle_files::<LinearDecoder, P>(frames)
    }

    /// Drizzle frames already held in memory after their stack by `pass`, consuming them.
    ///
    /// # Errors
    ///
    /// As [`Self::drizzle_paths`], but for the loads.
    pub fn drizzle_images(
        &self,
        frames: Vec<DrizzleFrame<LinearImage>>,
        pass: &RegisteredPass,
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<StackProduct, DrizzleError> {
        self.begin(frames.len(), pass, ingest, monitor)?
            .drizzle_held(frames)
    }

    /// Drizzle calibrated, un-demosaiced sensor frames from disk (mosaic FITS or camera RAW): CFA
    /// (Bayer or X-Trans) drizzle.
    ///
    /// Each photosite deposits into the output channel of its color alone, so an output pixel no
    /// photosite of a color reached holds the fill in that channel. That takes many well-dithered
    /// frames; a few undithered frames are better demosaiced and stacked. The stack by `pass` is of
    /// the frames demosaiced. Register them on [`CfaImage::green_proxy`], which interpolates
    /// nothing but the green the stars are measured on.
    ///
    /// A RAW file is decoded as it stands: the drizzle calibrates nothing. Calibrate the frames
    /// first, and drizzle the calibrated mosaics, through [`Self::drizzle_cfa_images`] or as FITS
    /// files.
    ///
    /// # Errors
    ///
    /// As [`Self::drizzle_paths`], and for a frame whose mosaic pattern differs from the first
    /// frame's.
    pub fn drizzle_cfa_paths<P: AsRef<Path>>(
        &self,
        frames: Vec<DrizzleFrame<P>>,
        pass: &RegisteredPass,
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<StackProduct, DrizzleError> {
        self.begin(frames.len(), pass, ingest, monitor)?
            .drizzle_files::<CfaDecoder, P>(frames)
    }

    /// Drizzle calibrated mosaics already held in memory after their stack by `pass`, consuming
    /// them: the counterpart to [`Self::drizzle_cfa_paths`].
    ///
    /// # Errors
    ///
    /// As [`Self::drizzle_cfa_paths`], but for the loads.
    pub fn drizzle_cfa_images(
        &self,
        frames: Vec<DrizzleFrame<CfaImage>>,
        pass: &RegisteredPass,
        ingest: &IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<StackProduct, DrizzleError> {
        self.begin(frames.len(), pass, ingest, monitor)?
            .drizzle_held(frames)
    }

    /// A drizzle of `frame_count` frames under this configuration, taking its memory reading and
    /// decode policy from `ingest`, and its progress and cancel token from `monitor`.
    ///
    /// # Errors
    ///
    /// No frames, or a configuration that dooms the run, before any frame is read.
    fn begin<'a>(
        &'a self,
        frame_count: usize,
        pass: &RegisteredPass,
        ingest: &'a IngestConfig,
        monitor: ProgressMonitor,
    ) -> Result<DrizzleRun<'a>, DrizzleError> {
        if frame_count == 0 {
            return Err(StackError::NoFrames.into());
        }
        self.validate()?;
        // A stack that leaves no outlier out holds a share of each hit, and holding a frame to it
        // would reject the good pixels beside the bad ones.
        let rejection = self.rejection.filter(|_| pass.stack.combine.clips());
        Ok(DrizzleRun {
            config: self,
            rejection,
            combiner: Combiner::checked(StackConfig {
                quality: match rejection {
                    Some(_) => QualityPlanes::SCATTER,
                    None => QualityPlanes::IMAGE_ONLY,
                },
                ..pass.stack
            })
            .map_err(StackError::from)?,
            warp: pass.warp,
            planes: pass.stack.quality,
            ingest: IngestRun::new(ingest, monitor),
        })
    }
}
