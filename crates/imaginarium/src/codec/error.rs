use std::{fmt, io};

use thiserror::Error;
use zune_jpeg::errors::DecodeErrors;

use crate::codec::raster_format::RasterFormat;
use crate::color::color_format::ColorFormat;
use crate::error::DescError;
use crate::interleaved::interleaved_desc::InterleavedDesc;

/// Why bytes do not decode as a raster, or an image does not encode as one.
#[derive(Debug, Error)]
pub enum CodecError {
    #[error("PNG or JPEG codec error")]
    Image(#[from] image::ImageError),
    /// A JPEG that does not decode, one cut short included.
    #[error("JPEG decoder error")]
    Jpeg(#[from] DecodeErrors),
    #[error("TIFF codec error")]
    Tiff(#[from] tiff::TiffError),
    /// The last of the encoded bytes; a write that fails earlier is in the codec's own error.
    #[error("the encoded image does not write")]
    Write(#[source] io::Error),
    #[error("unsupported color type {0:?}")]
    ImageColor(image::ColorType),
    #[error("unsupported TIFF color type {0:?}")]
    TiffColor(tiff::ColorType),
    #[error("unsupported TIFF sample type {0}")]
    TiffSamples(TiffSampleType),
    /// A TIFF of samples neither 8, 16 nor 32 bits wide, which no format holds unpacked at its
    /// full scale.
    #[error("unsupported TIFF sample width of {0} bits")]
    TiffBitDepth(u8),
    /// A TIFF that decodes to another count of samples than its color type and size state, as a
    /// planar file does.
    #[error("a TIFF stating a {desc} image decodes to {decoded} samples")]
    TiffLayout {
        desc: InterleavedDesc,
        decoded: usize,
    },
    /// A strip or tile lies past the end of the file: the file was cut short.
    #[error("chunk {chunk} of the TIFF ends at byte {end} of a file of {file_len}")]
    TiffChunkRange {
        chunk: usize,
        end: u64,
        file_len: u64,
    },
    /// Samples past the color, in a layout the decoder misreads: under a predictor, or in tiles
    /// that reach past the image's right edge.
    #[error("unsupported TIFF of {stored} samples a pixel, {read} of them its color")]
    TiffExtraSamples { stored: u16, read: u16 },
    #[error("the file states no image")]
    Desc(#[from] DescError),
    #[error("{format} cannot store {color_format}")]
    Unstorable {
        format: RasterFormat,
        color_format: ColorFormat,
    },
    #[error("the file states {stated} bytes of samples, past the {max_bytes} a decode may take")]
    Oversized { stated: u64, max_bytes: u64 },
    /// The system refused the memory the samples take.
    #[error("the file states {stated} bytes of samples, more memory than the system gives")]
    Unallocatable { stated: u64 },
    #[error("{desc} is larger than an image file can hold")]
    TooLarge { desc: InterleavedDesc },
}

/// The TIFF sample types no color format holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiffSampleType {
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
    F16,
    F64,
}

impl fmt::Display for TiffSampleType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F16 => "f16",
            Self::F64 => "f64",
        })
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::io;

    use common::{ErrorChain, USize2};

    use crate::codec::error::{CodecError, TiffSampleType};
    use crate::codec::raster_format::RasterFormat;
    use crate::color::color_format::ColorFormat;
    use crate::error::DescError;
    use crate::interleaved::interleaved_desc::InterleavedDesc;

    /// A wrapped foreign error is the source alone, out of the message; a case of imaginarium's own has
    /// no source.
    #[test]
    fn only_a_wrapped_cause_is_reachable_through_source() {
        let truncated = || io::Error::new(io::ErrorKind::UnexpectedEof, "truncated");

        for (error, message, chain) in [
            (
                CodecError::from(image::ImageError::IoError(truncated())),
                "PNG or JPEG codec error",
                "PNG or JPEG codec error: truncated",
            ),
            (
                CodecError::from(tiff::TiffError::IoError(truncated())),
                "TIFF codec error",
                "TIFF codec error: truncated",
            ),
            (
                CodecError::from(DescError::ZeroWidth),
                "the file states no image",
                "the file states no image: width must be positive",
            ),
        ] {
            assert_eq!(error.to_string(), message);
            assert_eq!(ErrorChain::new(&error).to_string(), chain);
        }

        let desc = InterleavedDesc::new(USize2::new(3, 2), ColorFormat::RGB_F32);
        for (error, message) in [
            (
                CodecError::Unstorable {
                    format: RasterFormat::Png,
                    color_format: ColorFormat::RGB_F32,
                },
                "PNG cannot store RGB f32",
            ),
            (
                CodecError::TooLarge { desc },
                "3x2 RGB f32 is larger than an image file can hold",
            ),
            (
                CodecError::TiffSamples(TiffSampleType::F64),
                "unsupported TIFF sample type f64",
            ),
        ] {
            assert_eq!(error.to_string(), message);
            assert!(error.source().is_none());
        }
    }
}
