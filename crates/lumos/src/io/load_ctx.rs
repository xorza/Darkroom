//! Shared decode policy: cancellation, resource controls, and format policy.

use std::fs::File;
use std::io::BufReader;
use std::num::NonZeroUsize;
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

/// How a file decodes, the cancel token its decode polls, and the threads it may run on.
#[derive(Debug, Clone)]
pub struct LoadCtx {
    pub decode: DecodeConfig,
    /// Cancellation token polled between bounded decode stages.
    pub cancel: CancelToken,
    /// Threads one decode may use inside a decoder that parallelizes itself (LibRaw's tiled CR3,
    /// compressed Fuji and Panasonic v8). A run decoding several frames at once shares them out.
    pub(crate) decode_threads: NonZeroUsize,
}

impl LoadCtx {
    /// A context decoding under `decode` and polling `cancel`, one decode at a time.
    pub fn new(decode: DecodeConfig, cancel: CancelToken) -> Self {
        Self {
            decode,
            cancel,
            decode_threads: NonZeroUsize::new(par::threads()).expect("rayon has a thread at least"),
        }
    }

    /// This context for `slots` decodes at once, each with an equal share of the threads, one at
    /// least; see [`Self::decode_threads`].
    pub(crate) fn for_decode_slots(&self, slots: usize) -> Self {
        Self {
            decode_threads: threads_per_decode(self.decode_threads.get(), slots),
            ..self.clone()
        }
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
            par::iter_mut(image.channel_mut(channel, Edit::KeepsScale).pixels_mut())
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

/// The threads each of `slots` decodes running at once gets of `cores`: an equal share, one at
/// least.
const fn threads_per_decode(cores: usize, slots: usize) -> NonZeroUsize {
    debug_assert!(slots > 0, "a run decodes in one slot at least");
    match NonZeroUsize::new(cores / slots) {
        Some(share) => share,
        None => NonZeroUsize::MIN,
    }
}

impl Default for LoadCtx {
    fn default() -> Self {
        Self::new(DecodeConfig::default(), CancelToken::never())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sixteen cores over one decode give it all sixteen, over four slots four each, over five
    /// three (15 of 16, never 20), and over more slots than cores one each.
    #[test]
    fn decodes_share_the_cores() {
        for (cores, slots, threads) in [(16, 1, 16), (16, 4, 4), (16, 5, 3), (4, 8, 1), (1, 1, 1)] {
            assert_eq!(
                threads_per_decode(cores, slots).get(),
                threads,
                "{cores} cores over {slots}"
            );
        }
    }
}
