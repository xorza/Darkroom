//! [`InputFormat`]: which decoder a file's extension routes it to, and the extensions each one
//! reads.

use std::path::Path;

use imaginarium::{RasterFormat, SUPPORTED_EXTENSIONS};

use crate::io::error::{ImageError, LoadError};

/// The extensions of a FITS file, with fpack's `fz`, the last extension of a `.fits.fz`.
const FITS_EXTENSIONS: &[&str] = &["fits", "fit", "fts", "fz"];

/// Camera-RAW extensions: the formats LibRaw decodes, as digiKam's libkdcraw lists them, with
/// Canon's CR3. `.hdr` (Hasselblad) is left out: it names Radiance HDR images far more often.
/// Sigma's X3F and GoPro's GPR are left out: LibRaw needs the X3F tools and the GPR SDK for them,
/// which this build does not include.
pub const RAW_EXTENSIONS: &[&str] = &[
    "3fr", "arw", "bay", "bmq", "cap", "cine", "cr2", "cr3", "crw", "cs1", "dc2", "dcr", "dng",
    "drf", "dsc", "erf", "fff", "ia", "iiq", "k25", "kc2", "kdc", "mdc", "mef", "mos", "mrw",
    "nef", "nrw", "orf", "pef", "ptx", "pxn", "qtk", "raf", "raw", "rdc", "rw2", "rwl", "rwz",
    "sr2", "srf", "srw", "sti",
];

/// The extension of every file a camera's frame comes in, FITS then camera RAW: what
/// [`LoadCtx::cfa`](crate::LoadCtx::cfa) decodes.
pub const CFA_EXTENSIONS: &[&str] =
    &joined::<{ FITS_EXTENSIONS.len() + RAW_EXTENSIONS.len() }>(&[FITS_EXTENSIONS, RAW_EXTENSIONS]);

/// Every file extension [`LoadCtx::preview`](crate::LoadCtx::preview) accepts, in the order its
/// loader tries them: FITS, camera RAW, then imaginarium's formats.
pub const PREVIEW_IMAGE_EXTENSIONS: &[&str] = &joined::<
    { CFA_EXTENSIONS.len() + SUPPORTED_EXTENSIONS.len() },
>(&[CFA_EXTENSIONS, &SUPPORTED_EXTENSIONS]);

/// The extensions of `lists`, `N` in all, one list after the other.
const fn joined<const N: usize>(lists: &[&[&'static str]]) -> [&'static str; N] {
    let mut table = [""; N];
    let mut next = 0;
    let mut list = 0;
    while list < lists.len() {
        let mut idx = 0;
        while idx < lists[list].len() {
            table[next] = lists[list][idx];
            next += 1;
            idx += 1;
        }
        list += 1;
    }
    assert!(next == N);
    table
}

/// The container a file's extension names, which decides the decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputFormat {
    Fits,
    CameraRaw,
    Raster(RasterFormat),
}

impl InputFormat {
    pub(crate) fn of(path: &Path) -> Result<Self, ImageError> {
        let extension = path.extension().and_then(|extension| extension.to_str());
        let named_by = |list: &[&str]| {
            extension.is_some_and(|extension| {
                list.iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            })
        };
        if named_by(FITS_EXTENSIONS) {
            Ok(Self::Fits)
        } else if named_by(RAW_EXTENSIONS) {
            Ok(Self::CameraRaw)
        } else {
            extension
                .and_then(RasterFormat::from_extension)
                .map(Self::Raster)
                .ok_or_else(|| ImageError::new(path, LoadError::UnsupportedFormat))
        }
    }
}

#[cfg(test)]
mod tests;
