//! FITS fixtures: an image written through fits-well, a file rewritten with edits, a file decoded
//! from its bytes, and the FITS record of a loaded one.

use std::io::Cursor;
use std::path::Path;

use common::fs;
use fits_well::header::{Header, keywords};
use fits_well::image::Borrowed;
use fits_well::{FitsReader, FitsWriter};

use crate::image::cfa::cfa_image::CfaImage;
use crate::image::flat_gain::shared_gains::SharedGains;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::fits_transfer_provenance::FitsTransferProvenance;
use crate::image::metadata::image_provenance::SourceProvenance;
use crate::io::error::{ImageError, LoadError, ScaleRefusal};
use crate::io::fits::decode::fits_file::FitsFile;
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::load_ctx::LoadCtx;

pub(crate) fn fits_bytes(image: Borrowed<'_>, header: Option<&Header>) -> Vec<u8> {
    let mut writer = FitsWriter::new(Vec::new());
    writer.write_image(image, header).unwrap();
    writer.into_inner()
}

pub(crate) fn write_fits(path: &Path, image: Borrowed<'_>, header: Option<&Header>) {
    fs::write(path, fits_bytes(image, header)).unwrap();
}

/// The FITS file of `bytes`, open with the image `ctx`'s options select.
pub(crate) fn open_fits<'a>(
    bytes: &'a [u8],
    ctx: &LoadCtx,
) -> Result<FitsFile<Cursor<&'a [u8]>>, FitsLoadError> {
    FitsFile::new(Cursor::new(bytes), ctx)
}

/// The FITS file of `bytes` loaded as a linear image under `ctx`, sharing its gain with no other
/// frame.
pub(crate) fn load_linear(bytes: &[u8], ctx: &LoadCtx) -> Result<LinearImage, FitsLoadError> {
    open_fits(bytes, ctx)?.linear(ctx, &SharedGains::default())
}

/// The FITS file of `bytes` loaded as a sensor frame under `ctx`, sharing its gain with no other
/// frame.
pub(crate) fn load_cfa(bytes: &[u8], ctx: &LoadCtx) -> Result<CfaImage, FitsLoadError> {
    open_fits(bytes, ctx)?.cfa(ctx, &SharedGains::default())
}

/// What edits an HDU of a file being rewritten, given its index, header and unpadded data; `false`
/// drops the HDU. A name for each closure that does; nothing implements it by hand.
pub(crate) trait HduEdit: FnMut(usize, &mut Header, &mut Vec<u8>) -> bool {}

impl<F> HduEdit for F where F: FnMut(usize, &mut Header, &mut Vec<u8>) -> bool {}

/// `bytes`, a FITS file, rewritten with fresh checksums, each HDU passed through `edit` first: a
/// file the loader trusts, so a test reaches the checks behind the checksum.
pub(crate) fn rewritten_fits(bytes: &[u8], edit: impl HduEdit) -> Vec<u8> {
    rewritten_by(FitsWriter::new(Vec::new()).with_checksums(), bytes, edit)
}

/// `bytes`, a FITS file, as a program that keeps no checksum saves it again, each header passed
/// through `edit`.
pub(crate) fn unsummed_fits(bytes: &[u8], edit: impl Fn(&mut Header)) -> Vec<u8> {
    rewritten_by(FitsWriter::new(Vec::new()), bytes, |_, header, _| {
        for sum in [keywords::CHECKSUM, keywords::DATASUM] {
            header.remove(sum).unwrap();
        }
        edit(header);
        true
    })
}

fn rewritten_by(mut writer: FitsWriter<Vec<u8>>, bytes: &[u8], mut edit: impl HduEdit) -> Vec<u8> {
    let mut reader = FitsReader::from_bytes(bytes).unwrap();
    for idx in 0..reader.hdus().len() {
        let mut header = reader.hdus()[idx].header.clone();
        let mut data = reader.read_data_unit(idx).unwrap();
        if edit(idx, &mut header, &mut data) {
            writer.write_raw_hdu(&header, &data).unwrap();
        }
    }
    writer.into_inner()
}

pub(crate) fn rewrite_fits(path: &Path, edit: impl HduEdit) {
    fs::write(path, rewritten_fits(&fs::read(path).unwrap(), edit)).unwrap();
}

pub(crate) fn fits_transfer(image: &LinearImage) -> &FitsTransferProvenance {
    match image
        .metadata
        .derived
        .provenance()
        .map(|provenance| &provenance.source)
    {
        Some(SourceProvenance::Fits(transfer)) => transfer,
        other => panic!("expected an image the FITS decoder produced, got {other:?}"),
    }
}

/// An error that can hold a FITS refusal: the load's own, or the one a caller of an entry point
/// receives.
pub(crate) trait FitsFailure: std::fmt::Debug {
    fn refusal(self) -> Option<FitsRefusal>;
}

impl FitsFailure for ImageError {
    fn refusal(self) -> Option<FitsRefusal> {
        match self.kind {
            LoadError::Fits(error) => error.refusal(),
            _ => None,
        }
    }
}

impl FitsFailure for FitsLoadError {
    fn refusal(self) -> Option<FitsRefusal> {
        match self {
            Self::Refused(reason) => Some(reason),
            _ => None,
        }
    }
}

/// Why `error` refused a FITS file; panics on any other error.
pub(crate) fn fits_refusal(error: impl FitsFailure) -> FitsRefusal {
    let shown = format!("{error:?}");
    error
        .refusal()
        .unwrap_or_else(|| panic!("expected an unsupported-FITS refusal, got {shown}"))
}

/// Why the scale of a FITS file's samples was refused; panics on any other error.
pub(crate) fn scale_refusal(error: FitsLoadError) -> ScaleRefusal {
    match error {
        FitsLoadError::Scale(refusal) => refusal,
        other => panic!("expected a scale refusal, got {other:?}"),
    }
}
