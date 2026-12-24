use std::io::{Read, Seek, Write};
use std::path::Path;

use common::fs;
use fits_well::FitsReader;
use fits_well::header::{Header, Keyword};

use crate::image::cfa::cfa_image::CfaImage;
use crate::io::error::WriteError;
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::fits::frame_file;
use crate::io::fits::linear::LINEAR_FITS_FORMAT;
use crate::io::fits::lumos_format::{FORMAT_KEYWORD, LumosFormat};
use crate::io::fits::metadata;
use crate::io::fits::metadata::domain_keywords;
use crate::io::fits::plane_hdu::{FloatPlanes, PlaneHdu};

/// 6: the scale stated in `LUMSCALE` beside `BSCALE`, which another program may rewrite. 5: every flag
/// is kept, in a `LUMFLAGS` extension, and the header records each part calibration
/// removed (`LUMCALB`, `LUMCALD`, `LUMCALF`) and what its dark was compared on (`LUMDK*`). A file
/// of an earlier version is refused, so a master cached by one, whose record is missing, is rebuilt
/// instead.
pub(super) const CFA_FITS_FORMAT: LumosFormat = LumosFormat {
    name: "CFAIMAGE",
    version: 6,
};

/// The key a master cache kept the image under, as hex digits.
const MASTER_KEY: Keyword = Keyword::new("LUMKEY");

#[derive(Debug, Clone, Copy)]
pub(crate) struct CfaFitsHduMetadata<'a> {
    pub(crate) extname: Option<&'a str>,
    /// The `IMAGETYP` to write, `None` for the one the image's metadata holds.
    pub(crate) image_type: Option<&'a str>,
    pub(crate) prepared: bool,
    pub(crate) master_key: Option<&'a str>,
}

/// Refuse a file whose `primary` header names a Lumos container of other than one image, such as
/// a calibration bundle.
pub(super) fn validate_container_format(primary: Option<&Header>) -> Result<(), FitsLoadError> {
    if let Some(primary) = primary
        && let Some(format) = primary.get_text(FORMAT_KEYWORD)?
        && format != CFA_FITS_FORMAT.name
        && format != LINEAR_FITS_FORMAT.name
    {
        return Err(FitsLoadError::from(FitsRefusal::NotStandaloneImage {
            format: format.to_owned(),
        }));
    }
    Ok(())
}

/// Write `image` to `path` as a checksummed floating-point FITS file — see [`write`](fn@write).
pub(crate) fn save(path: &Path, image: &CfaImage) -> Result<(), WriteError> {
    fs::publish(path, fs::PublicationMode::Durable, |file| {
        write(image, file)
    })
}

/// As [`save`], the primary header stating `key`, which [`read_master_key`] reads back. Durable, as
/// a file a crash left torn states no key, and a cache takes it for somebody's own.
pub(crate) fn save_master(path: &Path, image: &CfaImage, key: &str) -> Result<(), WriteError> {
    fs::publish(path, fs::PublicationMode::Durable, |file| {
        write_with(image, Some(key), file)
    })
}

/// The master key `source` states, from its primary header alone; `None` for a file that states
/// none, or that another program wrote since. A file of another version of the format states its
/// key too, so a cache knows it for its own.
pub(crate) fn read_master_key(source: impl Read + Seek) -> Result<Option<String>, FitsLoadError> {
    let reader = FitsReader::open(source)?;
    let Some(primary) = reader.hdus().first() else {
        return Ok(None);
    };
    let header = &primary.header;
    if !CFA_FITS_FORMAT.names(header)? {
        return Ok(None);
    }
    let Some(key) = header.get_text(MASTER_KEY)? else {
        return Ok(None);
    };
    let written = domain_keywords::read(header, &primary.image_metadata()?)?.is_some();
    Ok(written.then(|| key.to_owned()))
}

/// Write `image`, a sensor-domain image, to `out` as a checksummed floating-point FITS file: the
/// primary HDU, then its flags and its flat gain when it has them.
pub(crate) fn write(image: &CfaImage, out: impl Write + Seek) -> Result<(), WriteError> {
    write_with(image, None, out)
}

fn write_with(
    image: &CfaImage,
    master_key: Option<&str>,
    out: impl Write + Seek,
) -> Result<(), WriteError> {
    let primary = hdu(
        image,
        CfaFitsHduMetadata {
            extname: None,
            image_type: None,
            prepared: false,
            master_key,
        },
    )?;
    frame_file::write(&primary, image, out)?;
    Ok(())
}

/// The HDU of `cfa` with its per-HDU `hdu_metadata`: its mosaic, `NO_DATA` backed out as NaN, the
/// standard's own blank. Without it the samples under those pixels (a decoder fill, or the median
/// `CfaImage::repair_nulls` put there) would reload as measurements in a reader that does not
/// know the `LUMFLAGS` extension.
pub(crate) fn hdu<'a>(
    cfa: &'a CfaImage,
    hdu_metadata: CfaFitsHduMetadata<'_>,
) -> Result<PlaneHdu<FloatPlanes<'a>>, WriteError> {
    let mut header = Header::new();
    CFA_FITS_FORMAT.stamp(&mut header)?;
    if let Some(extname) = hdu_metadata.extname {
        header.set("EXTNAME", extname)?;
    }
    if hdu_metadata.prepared {
        header.set("LUMPREP", true)?;
    }
    if let Some(key) = hdu_metadata.master_key {
        header.set(MASTER_KEY, key)?;
    }
    metadata::write_image(&mut header, &cfa.metadata, hdu_metadata.image_type)?;
    metadata::write_row_order(&mut header, &cfa.metadata)?;
    metadata::write_cfa(
        &mut header,
        &cfa.metadata,
        cfa.cfa_type(),
        cfa.data().height(),
    )?;
    Ok(PlaneHdu {
        header,
        shape: [cfa.data().width(), cfa.data().height()]
            .into_iter()
            .collect(),
        scaling: domain_keywords::scaling(&cfa.metadata),
        source: FloatPlanes::blanking([cfa.data().pixels()].into_iter().collect(), cfa.flags()),
    })
}

#[cfg(test)]
mod tests;
