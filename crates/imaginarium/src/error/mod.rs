use std::{fmt, io};

use common::USize2;
use thiserror::Error;
use zune_jpeg::errors::DecodeErrors;

use crate::codec::raster_format::RasterFormat;
use crate::color::color_format::{ColorFormat, SampleType};
use crate::interleaved::interleaved_desc::InterleavedDesc;

/// Why a size and a pixel layout describe no image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum DescError {
    #[error("width must be positive")]
    ZeroWidth,
    #[error("height must be positive")]
    ZeroHeight,
    #[error("only 1 (mono) or 3 (RGB) planes supported, got {count}")]
    Channels { count: usize },
    #[error("an RGB plane of {got} beside a first of {expected}")]
    PlaneSize { expected: USize2, got: USize2 },
    #[error("{size} pixels of {pixel_byte_len} bytes overflow usize")]
    TooLarge { size: USize2, pixel_byte_len: usize },
}

impl DescError {
    /// `Ok` for a size of at least one pixel whose pixels of `pixel_byte_len` bytes a `usize`
    /// counts, else the first rule broken.
    pub(crate) const fn check_size(size: USize2, pixel_byte_len: usize) -> Result<(), Self> {
        let USize2 { width, height } = size;
        if width == 0 {
            return Err(Self::ZeroWidth);
        }
        if height == 0 {
            return Err(Self::ZeroHeight);
        }
        let byte_len = match width.checked_mul(height) {
            Some(pixel_count) => pixel_count.checked_mul(pixel_byte_len),
            None => None,
        };
        match byte_len {
            Some(_) => Ok(()),
            None => Err(Self::TooLarge {
                size,
                pixel_byte_len,
            }),
        }
    }
}

/// Bytes that are not the pixels of the descriptor they came with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{byte_len} bytes are no {desc} image, which holds {}", desc.byte_len())]
pub struct ByteLenError {
    pub desc: InterleavedDesc,
    pub byte_len: usize,
}

/// Why an interleaved image has no planes of the kind asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PlanesError {
    /// Planes hold no alpha: [`InterleavedImage::without_alpha`](crate::InterleavedImage::without_alpha)
    /// names the drop.
    #[error("a {color_format} image has an alpha channel, which planes do not hold")]
    Alpha { color_format: ColorFormat },
    #[error("cannot deinterleave a {color_format} image into {plane_count} {sample_type} planes")]
    Mismatch {
        color_format: ColorFormat,
        plane_count: usize,
        sample_type: SampleType,
    },
}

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
    #[error("the file states no image")]
    Desc(#[from] DescError),
    #[error("{format} cannot store {color_format}")]
    Unstorable {
        format: RasterFormat,
        color_format: ColorFormat,
    },
    #[error("the file states {stated} bytes of samples, past the {max_bytes} a decode may take")]
    Oversized { stated: u64, max_bytes: u64 },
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

/// Why the GPU or one of its buffers is not there.
#[cfg(feature = "wgpu")]
#[derive(Debug, Error)]
pub enum GpuError {
    #[error("no suitable GPU adapter")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("the GPU device does not open")]
    Device(#[from] wgpu::RequestDeviceError),
    /// An image whose buffer, `byte_len` bytes, is past the `max` the device binds.
    #[error("a {desc} image needs a {byte_len}-byte buffer; this device binds at most {max}")]
    BufferTooLarge {
        desc: InterleavedDesc,
        byte_len: u64,
        max: u64,
    },
    #[error("the GPU buffer does not map")]
    Map(#[from] wgpu::BufferAsyncError),
}

#[cfg(test)]
mod tests;
