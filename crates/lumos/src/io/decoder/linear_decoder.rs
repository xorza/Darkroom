//! [`LinearDecoder`]: frames read as linear images.

use std::path::Path;

use imaginarium::PlanarImage;

use crate::frame::frame_info::DecoderBytes;
use crate::image::flat_gain::shared_gains::SharedGains;
use crate::image::linear_image::LinearImage;
use crate::io::decoder::decoder_kind::DecoderKind;
use crate::io::decoder::{Decoder, Peek};
use crate::io::error::{ImageError, ScientificRefusal};
use crate::io::fits::decode::fits_file::FitsFile;
use crate::io::input_format::InputFormat;
use crate::io::load_ctx::LoadCtx;
use crate::io::raster;

#[derive(Debug)]
pub(crate) struct LinearDecoder;

impl Decoder for LinearDecoder {
    type Samples = PlanarImage;
    type Read = FitsFile;
    const KIND: DecoderKind = DecoderKind::Linear;

    fn load(path: &Path, ctx: &LoadCtx, gains: &SharedGains) -> Result<LinearImage, ImageError> {
        ctx.check_cancelled(path)?;
        match InputFormat::of(path)? {
            InputFormat::Fits => ctx.fits(path, |file| file.linear(ctx, gains)),
            InputFormat::CameraRaw => Err(ImageError::new(path, ScientificRefusal::CameraRaw)),
            InputFormat::Raster(format) => {
                ctx.raster(path, |source| raster::linear(source, format, ctx))
            }
        }
    }

    fn read_len(read: &FitsFile) -> usize {
        read.held_bytes()
    }

    fn load_read(
        read: FitsFile,
        path: &Path,
        ctx: &LoadCtx,
        gains: &SharedGains,
    ) -> Result<LinearImage, ImageError> {
        ctx.check_cancelled(path)?;
        read.linear(ctx, gains)
            .map_err(|error| ImageError::new(path, error))
    }

    /// A FITS header answers without a decode, and its open file goes to the load. A float TIFF
    /// has no header this reads apart from its pixels.
    fn peek(path: &Path, ctx: &LoadCtx) -> Option<Peek<FitsFile>> {
        match InputFormat::of(path).ok()? {
            InputFormat::Fits => ctx.fits(path, FitsFile::linear_peek).ok(),
            InputFormat::CameraRaw | InputFormat::Raster(_) => None,
        }
    }

    /// A raster decode holds its interleaved samples beside the planes it makes of them.
    fn decoded_beside(path: &Path, image: &LinearImage) -> DecoderBytes {
        match InputFormat::of(path) {
            Ok(InputFormat::Raster(_)) => raster::decoded_beside(image.desc()),
            Ok(InputFormat::Fits | InputFormat::CameraRaw) | Err(_) => DecoderBytes::default(),
        }
    }
}
