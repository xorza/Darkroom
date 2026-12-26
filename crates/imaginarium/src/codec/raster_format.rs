//! [`RasterFormat`]: the image file formats imaginarium reads and writes.

use std::fmt;
use std::io::{BufRead, BufWriter, Seek, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::codec;
use crate::codec::error::CodecError;
use crate::codec::jpeg_quality::JpegQuality;
use crate::interleaved::interleaved_image::InterleavedImage;

/// An image file format imaginarium reads and writes, named by the file's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RasterFormat {
    Png,
    Jpeg,
    Tiff,
}

impl RasterFormat {
    pub const ALL: [Self; 3] = [Self::Png, Self::Jpeg, Self::Tiff];

    /// The lowercase extensions that name this format, the usual one first.
    pub const fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Png => &["png"],
            Self::Jpeg => &["jpg", "jpeg"],
            Self::Tiff => &["tiff", "tif"],
        }
    }

    pub fn from_extension(extension: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|format| {
            format
                .extensions()
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
    }

    /// Decodes from a reader into the image as it is seen: turned as its orientation tag says, its
    /// alpha straight. Refuses, before allocating, a header that states more than `max_bytes` of
    /// samples, like the image crate's `Limits::max_alloc`, or more than the system gives.
    pub fn decode(
        self,
        mut input: impl BufRead + Seek,
        max_bytes: u64,
    ) -> Result<InterleavedImage, CodecError> {
        codec::decode(&mut input, self, max_bytes)
    }

    /// Encodes into `out` through a buffer of its own, flushed before it returns, so a write that
    /// fails at the end is this call's error. `quality` is read for a JPEG alone.
    pub fn encode(
        self,
        image: &InterleavedImage,
        quality: JpegQuality,
        out: impl Write + Seek,
    ) -> Result<(), CodecError> {
        let mut out = BufWriter::new(out);
        codec::encode(image, self, quality, &mut out)?;
        out.flush().map_err(CodecError::Write)
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(Self::from_extension)
    }
}

impl fmt::Display for RasterFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Tiff => "TIFF",
        })
    }
}

/// Every extension of every [`RasterFormat`], in [`RasterFormat::ALL`] order.
pub const SUPPORTED_EXTENSIONS: [&str; extension_count()] = {
    let mut extensions = [""; extension_count()];
    let mut next = 0;
    let mut format = 0;
    while format < RasterFormat::ALL.len() {
        let own = RasterFormat::ALL[format].extensions();
        let mut idx = 0;
        while idx < own.len() {
            extensions[next] = own[idx];
            next += 1;
            idx += 1;
        }
        format += 1;
    }
    extensions
};

const fn extension_count() -> usize {
    let mut count = 0;
    let mut format = 0;
    while format < RasterFormat::ALL.len() {
        count += RasterFormat::ALL[format].extensions().len();
        format += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::codec::raster_format::{RasterFormat, SUPPORTED_EXTENSIONS};

    #[test]
    fn extensions_name_their_format_in_any_case() {
        assert_eq!(SUPPORTED_EXTENSIONS, ["png", "jpg", "jpeg", "tiff", "tif"]);
        for format in RasterFormat::ALL {
            for extension in format.extensions() {
                assert_eq!(RasterFormat::from_extension(extension), Some(format));
                let upper = extension.to_ascii_uppercase();
                assert_eq!(RasterFormat::from_extension(&upper), Some(format));
            }
        }
        assert_eq!(RasterFormat::from_extension("fits"), None);
        assert_eq!(RasterFormat::from_extension(""), None);
        assert_eq!(
            RasterFormat::from_path(Path::new("dir.png/frame.Tif")),
            Some(RasterFormat::Tiff)
        );
        for path in ["frame", "frame.xyz", "png"] {
            assert_eq!(RasterFormat::from_path(Path::new(path)), None, "{path}");
        }
        let names = RasterFormat::ALL.map(|format| format.to_string());
        assert_eq!(names, ["PNG", "JPEG", "TIFF"]);
    }
}
