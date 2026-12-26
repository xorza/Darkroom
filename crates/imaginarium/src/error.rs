use common::USize2;
use thiserror::Error;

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
