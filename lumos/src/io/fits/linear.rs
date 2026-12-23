//! A [`LinearImage`] as one FITS image HDU, a plane or an RGB cube, and the file that holds it with
//! its flags and flat gain beside it.

use std::io::{Seek, Write};
use std::path::Path;

use arrayvec::ArrayVec;
use common::fs;
use fits_well::header::Header;

use crate::image::cfa::cfa_type::CfaType;
use crate::image::linear_image::LinearImage;
use crate::io::error::WriteError;
use crate::io::fits::frame_file;
use crate::io::fits::lumos_format::LumosFormat;
use crate::io::fits::metadata;
use crate::io::fits::metadata::domain_keywords;
use crate::io::fits::plane_hdu::{FloatPlanes, PlaneHdu};

/// 1: the samples normalized with the domain's scale as `BSCALE`, an RGB image as a cube of three
/// planes, `NO_DATA` as NaN in every channel.
pub(crate) const LINEAR_FITS_FORMAT: LumosFormat = LumosFormat {
    name: "LINIMAGE",
    version: 1,
};

/// The HDU of `linear`, the `cfa_type` mosaic when it is a stack of undemosaiced sensor frames:
/// its channels, `NO_DATA` as NaN in every one, as the CFA writer backs one out.
pub(crate) fn hdu(
    linear: &LinearImage,
    cfa_type: Option<CfaType>,
) -> Result<PlaneHdu<FloatPlanes<'_>>, WriteError> {
    let mut header = Header::new();
    LINEAR_FITS_FORMAT.stamp(&mut header)?;
    metadata::write_image(&mut header, &linear.metadata, None)?;
    metadata::write_row_order(&mut header, &linear.metadata)?;
    if let Some(cfa_type) = cfa_type {
        metadata::write_cfa(&mut header, &linear.metadata, cfa_type, linear.height())?;
    }
    let mut shape: ArrayVec<usize, 3> = [linear.width(), linear.height()].into_iter().collect();
    if linear.is_rgb() {
        shape.push(linear.channel_count());
    }
    Ok(PlaneHdu {
        header,
        shape,
        scaling: domain_keywords::scaling(&linear.metadata),
        source: FloatPlanes::blanking(
            (0..linear.channel_count())
                .map(|channel| linear.channel(channel).pixels())
                .collect(),
            linear.flags(),
        ),
    })
}

/// Write `image` to `path` as a checksummed floating-point FITS file — see [`write`](fn@write).
pub(crate) fn save(path: &Path, image: &LinearImage) -> Result<(), WriteError> {
    fs::publish(path, fs::PublicationMode::Durable, |file| {
        write(image, file)
    })
}

/// Write `image` to `out` as a checksummed floating-point FITS file: the primary HDU, then its
/// flags and its flat gain when it has them.
pub(crate) fn write(image: &LinearImage, out: impl Write + Seek) -> Result<(), WriteError> {
    let primary = hdu(image, None)?;
    frame_file::write(&primary, image, out)
}
