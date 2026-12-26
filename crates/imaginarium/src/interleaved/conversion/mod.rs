//! Format conversion: an [`InterleavedImage`]'s sample type and channel count, rows in parallel
//! through [`RowConversion`].

pub(crate) mod channels;
pub(crate) mod elements;
pub(crate) mod row_conversion;
pub(crate) mod scalar;
pub(crate) mod vector_conversion;

use common::par;
use rayon::prelude::*;

use crate::interleaved::conversion::row_conversion::RowConversion;
use crate::interleaved::interleaved_image::InterleavedImage;

/// Converts `from` into `to`'s format.
///
/// # Panics
/// Unless the two images share a size and differ in format; an equal format is a copy
/// the caller makes.
pub(crate) fn convert_image(from: &InterleavedImage, to: &mut InterleavedImage) {
    let (from_desc, to_desc) = (from.desc(), to.desc());
    assert_eq!(
        (from_desc.size().width, from_desc.size().height),
        (to_desc.size().width, to_desc.size().height),
        "source/target size mismatch"
    );
    let conversion = RowConversion::of(from_desc.color_format(), to_desc.color_format());

    let width = from_desc.size().width;
    let from_stride = from_desc.row_byte_len();
    let to_stride = to_desc.row_byte_len();
    let from_bytes = from.bytes();
    par::chunks_mut(to.bytes_mut(), to_stride)
        .enumerate()
        .for_each(|(y, to_row)| conversion.run(&from_bytes[y * from_stride..], to_row, width));
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
