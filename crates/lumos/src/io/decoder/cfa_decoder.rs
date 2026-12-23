//! [`CfaDecoder`]: frames read as undemosaiced sensor images.

use std::path::Path;

use crate::frame::frame_info::DecoderBytes;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::mosaic_plane::MosaicPlane;
use crate::image::flat_gain::shared_gains::SharedGains;
use crate::io::decoder::decoder_kind::DecoderKind;
use crate::io::decoder::{Decoder, Peek};
use crate::io::error::{ImageError, ScientificRefusal};
use crate::io::fits::decode::fits_file::FitsFile;
use crate::io::input_format::InputFormat;
use crate::io::load_ctx::LoadCtx;
use crate::io::raw;
use crate::io::raw::raw_file::RawFile;

#[derive(Debug)]
pub(crate) struct CfaDecoder;

/// What a sensor frame's header read leaves for its load, by the frame's format.
#[derive(Debug)]
pub(crate) enum CfaRead {
    Raw(RawFile),
    /// Boxed: a reader's buffers and scratch are several hundred bytes inline.
    Fits(Box<FitsFile>),
}

impl Decoder for CfaDecoder {
    type Samples = MosaicPlane;
    type Read = CfaRead;
    const KIND: DecoderKind = DecoderKind::Cfa;

    fn load(path: &Path, ctx: &LoadCtx, gains: &SharedGains) -> Result<CfaImage, ImageError> {
        ctx.check_cancelled(path)?;
        match InputFormat::of(path)? {
            InputFormat::Fits => ctx.fits(path, |file| file.cfa(ctx, gains)),
            InputFormat::CameraRaw => raw::load_cfa(path, ctx),
            InputFormat::Raster(_) => Err(ImageError::new(path, ScientificRefusal::RasterCfa)),
        }
    }

    fn read_len(read: &CfaRead) -> usize {
        match read {
            CfaRead::Raw(file) => file.len(),
            CfaRead::Fits(file) => file.held_bytes(),
        }
    }

    fn load_read(
        read: CfaRead,
        path: &Path,
        ctx: &LoadCtx,
        gains: &SharedGains,
    ) -> Result<CfaImage, ImageError> {
        ctx.check_cancelled(path)?;
        match read {
            CfaRead::Raw(file) => raw::load_cfa_read(file, path, ctx),
            CfaRead::Fits(file) => file
                .cfa(ctx, gains)
                .map_err(|error| ImageError::new(path, error)),
        }
    }

    /// A RAW or FITS header answers without a decode; a RAW file is read whole for it.
    fn peek(path: &Path, ctx: &LoadCtx) -> Option<Peek<CfaRead>> {
        match InputFormat::of(path).ok()? {
            InputFormat::Fits => {
                let peek = ctx.fits(path, FitsFile::cfa_peek).ok()?;
                Some(peek.map(|file| CfaRead::Fits(Box::new(file))))
            }
            InputFormat::CameraRaw => Some(raw::cfa_peek(path, ctx).ok()?.map(CfaRead::Raw)),
            InputFormat::Raster(_) => None,
        }
    }

    /// Every format this reads has a header [`Self::peek`] answers from, so a frame decoded first
    /// is one whose header did not read, and its load fails before it makes a frame.
    fn decoded_beside(_: &Path, _: &CfaImage) -> DecoderBytes {
        DecoderBytes::default()
    }
}
