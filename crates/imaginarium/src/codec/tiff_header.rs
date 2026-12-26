//! [`TiffHeader`]: what a TIFF's tags state, held to what the load can decode rightly.

use std::io::{Read, Seek};

use image as image_lib;
use image_lib::metadata::Orientation;
use tiff::decoder::{ChunkType, Decoder, Limits};
use tiff::tags::{ExtraSamples, Predictor, Tag};

use common::USize2;

use crate::codec;
use crate::codec::error::CodecError;
use crate::color::color_format::ChannelCount;

/// Every tag a TIFF load needs. A value states a file whose samples are within the cap and in
/// memory the system gives, whose chunks lie in the file and whose layout decodes rightly.
#[derive(Clone, Debug)]
pub(super) struct TiffHeader {
    pub(super) size: USize2,
    pub(super) channel_count: ChannelCount,
    pub(super) alpha: FileAlpha,
    pub(super) orientation: Orientation,
    /// What the decoder may allocate for this file.
    pub(super) limits: Limits,
}

/// How a file's color stands beside its alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileAlpha {
    /// As every format of the crate holds it, or no alpha at all.
    Straight,
    /// The color already multiplied by the alpha, TIFF's associated alpha.
    Premultiplied,
}

impl TiffHeader {
    /// The tags of `decoder`'s image, in a file of `file_len` bytes. `decoder` still has its default
    /// limits, so a tag that states a run of values past any real one is refused.
    pub(super) fn read<R: Read + Seek>(
        decoder: &mut Decoder<R>,
        file_len: u64,
        max_bytes: u64,
    ) -> Result<Self, CodecError> {
        let (channel_count, bits) = match decoder.colortype()? {
            tiff::ColorType::Gray(bits) => (ChannelCount::Mono, bits),
            tiff::ColorType::RGB(bits) => (ChannelCount::Rgb, bits),
            tiff::ColorType::RGBA(bits) => (ChannelCount::Rgba, bits),
            color => return Err(CodecError::TiffColor(color)),
        };
        // A sample of another width is packed, or scaled to no full scale of its type.
        if !matches!(bits, 8 | 16 | 32) {
            return Err(CodecError::TiffBitDepth(bits));
        }
        let (width, height) = decoder.dimensions()?;
        let size = USize2::new(width as usize, height as usize);
        let read = channel_count.count() as u16;
        let stored = decoder
            .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)?
            .unwrap_or(1);
        let tile_width = match decoder.get_chunk_type() {
            ChunkType::Strip => None,
            ChunkType::Tile => Some(decoder.get_tag_u32(Tag::TileWidth)?),
        };

        // Every sample type a load reads is as wide as its bit depth states, so the header alone
        // sets what the decode allocates: the samples, and a stored row of a tile, whose width
        // nothing else holds to the image's.
        let row_byte_len =
            |width: u32, samples: u16| u64::from(width) * u64::from(samples) * u64::from(bits / 8);
        let stated = row_byte_len(width, read).saturating_mul(u64::from(height));
        codec::check_stated(stated, max_bytes)?;
        if let Some(tile_width) = tile_width {
            codec::check_stated(row_byte_len(tile_width, stored), max_bytes)?;
        }
        check_extra_samples(decoder, width, tile_width, stored, read)?;
        check_chunks(decoder, file_len)?;

        let alpha = match decoder.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)? {
            Some(extra)
                if channel_count == ChannelCount::Rgba
                    && extra.first() == Some(&ExtraSamples::AssociatedAlpha.to_u16()) =>
            {
                FileAlpha::Premultiplied
            }
            _ => FileAlpha::Straight,
        };
        let orientation = decoder
            .find_tag_unsigned::<u16>(Tag::Orientation)?
            .and_then(|value| u8::try_from(value).ok())
            .and_then(Orientation::from_exif)
            .unwrap_or(Orientation::NoTransforms);

        // The struct is non-exhaustive, so it starts from the defaults. A chunk lies in the file, so
        // its compressed bytes are at most the file's.
        let in_memory = |byte_len: u64| usize::try_from(byte_len).unwrap_or(usize::MAX);
        let mut limits = Limits::default();
        limits.decoding_buffer_size = limits.decoding_buffer_size.max(in_memory(stated));
        limits.intermediate_buffer_size = in_memory(file_len);
        Ok(Self {
            size,
            channel_count,
            alpha,
            orientation,
            limits,
        })
    }
}

/// Refuses the layouts in which the decoder misreads a pixel of more samples than its color type
/// `read`s: it drops the others before it undoes the predictor, which ran over all of them, and
/// it writes the padding of a tile past the image's right edge into the next row.
fn check_extra_samples<R: Read + Seek>(
    decoder: &mut Decoder<R>,
    width: u32,
    tile_width: Option<u32>,
    stored: u16,
    read: u16,
) -> Result<(), CodecError> {
    if stored <= read {
        return Ok(());
    }
    let predicted = decoder
        .find_tag_unsigned::<u16>(Tag::Predictor)?
        .is_some_and(|predictor| predictor != Predictor::None.to_u16());
    let padded = tile_width.is_some_and(|tile_width| !width.is_multiple_of(tile_width));
    if predicted || padded {
        return Err(CodecError::TiffExtraSamples { stored, read });
    }
    Ok(())
}

/// Holds each strip or tile to a file of `file_len` bytes, as the JPEG decoder fills with a neutral
/// what a cut one lacks.
fn check_chunks<R: Read + Seek>(decoder: &mut Decoder<R>, file_len: u64) -> Result<(), CodecError> {
    let (offsets, byte_counts) = match decoder.get_chunk_type() {
        ChunkType::Strip => (Tag::StripOffsets, Tag::StripByteCounts),
        ChunkType::Tile => (Tag::TileOffsets, Tag::TileByteCounts),
    };
    let offsets = decoder.get_tag_u64_vec(offsets)?;
    let byte_counts = decoder.get_tag_u64_vec(byte_counts)?;
    for (chunk, (offset, byte_count)) in offsets.into_iter().zip(byte_counts).enumerate() {
        let end = offset.saturating_add(byte_count);
        if end > file_len {
            return Err(CodecError::TiffChunkRange {
                chunk,
                end,
                file_len,
            });
        }
    }
    Ok(())
}
