//! Shared decode policy: cancellation, resource controls, and format policy.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use common::{CancelToken, fs, par};
use rayon::prelude::*;

use crate::error::Cancelled;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::flat_gain::shared_gains::SharedGains;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::io::decode_config::DecodeConfig;
use crate::io::decoder::Decoder;
use crate::io::decoder::cfa_decoder::CfaDecoder;
use crate::io::decoder::linear_decoder::LinearDecoder;
use crate::io::error::{ImageError, LoadError, RasterLoadError};
use crate::io::fits::decode::fits_file::FitsFile;
use crate::io::fits::error::FitsLoadError;
use crate::io::fits::fits_load_config::FitsCubeInterpretation;
use crate::io::input_format::InputFormat;
use crate::io::{raster, raw};
use crate::noise::mosaic_noise_measure::MosaicNoiseMeasure;

/// How a file decodes, and the cancel token its decode polls.
#[derive(Debug, Clone)]
pub struct LoadCtx {
    pub decode: DecodeConfig,
    /// Cancellation token polled between bounded decode stages.
    pub cancel: CancelToken,
}

impl LoadCtx {
    /// A context decoding under `decode` and polling `cancel`.
    pub const fn new(decode: DecodeConfig, cancel: CancelToken) -> Self {
        Self { decode, cancel }
    }

    /// Load an already-linear scientific image: FITS without CFA metadata, or a floating-point
    /// TIFF.
    ///
    /// Camera RAW, mosaic FITS, integer TIFF, alpha TIFF, PNG, and JPEG are refused: load those
    /// with [`Self::cfa`] or [`Self::preview`].
    pub fn linear(&self, path: impl AsRef<Path>) -> Result<LinearImage, ImageError> {
        LinearDecoder::load(path.as_ref(), self, &SharedGains::default())
    }

    /// Load an undemosaiced sensor image from camera RAW or mosaic FITS.
    pub fn cfa(&self, path: impl AsRef<Path>) -> Result<CfaImage, ImageError> {
        CfaDecoder::load(path.as_ref(), self, &SharedGains::default())
    }

    /// Load a display or inspection image from FITS, camera RAW, TIFF, PNG, or JPEG, as planes: a
    /// mosaic demosaiced and clamped to `[0, 1]`, a raster in `f32` with its alpha dropped, and a
    /// three-plane FITS cube as RGB whatever [`FitsLoadConfig::cube`](crate::FitsLoadConfig::cube)
    /// says, since a preview is for looking. The science loaders, [`Self::linear`] and
    /// [`Self::cfa`], refuse an undeclared cube.
    pub fn preview(&self, path: impl AsRef<Path>) -> Result<LinearImage, ImageError> {
        let path = path.as_ref();
        self.check_cancelled(path)?;
        match InputFormat::of(path)? {
            InputFormat::Fits => {
                let mut ctx = self.clone();
                ctx.decode.fits.cube = FitsCubeInterpretation::Rgb;
                ctx.fits(path, |file| file.preview(&ctx))
            }
            InputFormat::CameraRaw => raw::load_preview(path, self),
            InputFormat::Raster(format) => {
                self.raster(path, |source| raster::preview(source, format, self))
            }
        }
    }

    /// `cfa` demosaiced for display, as [`Self::preview`] returns a mosaic: noise measured,
    /// demosaiced, then clamped to `[0, 1]` and recorded as clipped. The demosaic itself leaves
    /// the range (~1.06 out of RCD, ~1.16 out of Markesteijn at a step edge) and a frame's noise
    /// goes below black, so the clamp comes after the demosaic and the interpolation sees the
    /// samples as they are.
    pub(crate) fn demosaic_preview(&self, cfa: CfaImage) -> Result<LinearImage, Cancelled> {
        let noise = MosaicNoiseMeasure::of(&cfa).map(MosaicNoiseMeasure::measure);
        let mut image = cfa.demosaic(self.decode.xtrans_passes, noise, &self.cancel)?;
        for channel in 0..image.channel_count() {
            par::iter_mut(&mut image.channel_mut(channel, Edit::KeepsScale))
                .for_each(|sample| *sample = sample.clamp(0.0, 1.0));
        }
        if let Some(provenance) = image.metadata.derived.provenance_mut() {
            provenance.clipped = true;
        }
        Ok(image)
    }

    pub(crate) fn fits<T>(
        &self,
        path: &Path,
        load: impl FnOnce(FitsFile) -> Result<T, FitsLoadError>,
    ) -> Result<T, ImageError> {
        load(FitsFile::open(path, self)?).map_err(|error| ImageError::new(path, error))
    }

    pub(crate) fn raster<T>(
        &self,
        path: &Path,
        load: impl FnOnce(BufReader<File>) -> Result<T, RasterLoadError>,
    ) -> Result<T, ImageError> {
        fs::open(path)
            .map_err(RasterLoadError::from)
            .and_then(|file| load(BufReader::new(file)))
            .map_err(|error| ImageError::new(path, error))
    }

    pub(crate) fn check_cancelled(&self, path: &Path) -> Result<(), ImageError> {
        if self.cancel.is_cancelled() {
            return Err(ImageError::new(path, LoadError::Cancelled));
        }
        Ok(())
    }
}

impl Default for LoadCtx {
    fn default() -> Self {
        Self::new(DecodeConfig::default(), CancelToken::never())
    }
}
