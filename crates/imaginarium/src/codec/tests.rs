use std::io::{self, Cursor, Seek, SeekFrom, Write};

use common::USize2;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use tiff::decoder::Decoder;
use tiff::encoder::{Compression, DeflateLevel, TiffEncoder, colortype};
use tiff::tags::{ExtraSamples, Tag};

use crate::codec;
use crate::codec::error::{CodecError, TiffSampleType};
use crate::codec::jpeg_quality::JpegQuality;
use crate::codec::raster_format::RasterFormat;
use crate::color::color_format::ColorFormat;
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;
use crate::test_internals::{create_test_image, lena};

#[test]
fn lena_reads_as_packed_rgba() {
    let img = lena(ColorFormat::RGBA_U8);
    assert_eq!(
        img.desc(),
        InterleavedDesc::new(USize2::new(895, 551), ColorFormat::RGBA_U8)
    );
    assert_eq!(img.desc().row_byte_len(), 895 * 4);
    assert_eq!(img.bytes().len(), 895 * 4 * 551);
}

fn round_trip(
    image: &InterleavedImage,
    format: RasterFormat,
) -> Result<InterleavedImage, CodecError> {
    format.decode(encoded(image, format)?, u64::MAX)
}

fn encoded(image: &InterleavedImage, format: RasterFormat) -> Result<Cursor<Vec<u8>>, CodecError> {
    let mut file = Cursor::new(Vec::new());
    format.encode(image, JpegQuality::default(), &mut file)?;
    file.set_position(0);
    Ok(file)
}

/// TIFF stores all nine formats; each one reads back byte for byte.
#[test]
fn every_format_round_trips_through_tiff() {
    for format in ColorFormat::ALL {
        let image = create_test_image(format, USize2::new(17, 5), 3);
        let reloaded = round_trip(&image, RasterFormat::Tiff).unwrap();
        assert_eq!(reloaded.desc(), image.desc(), "{format}");
        assert_eq!(reloaded.bytes(), image.bytes(), "{format}");
    }
}

/// PNG stores the integer formats and reads them back byte for byte; it has no float.
#[test]
fn integer_formats_round_trip_through_png() {
    for format in ColorFormat::ALL {
        let image = create_test_image(format, USize2::new(17, 5), 3);
        let result = round_trip(&image, RasterFormat::Png);
        if format.sample_type.is_float() {
            assert!(
                matches!(result, Err(CodecError::Unstorable { format: RasterFormat::Png, color_format }) if color_format == format),
                "{format}"
            );
            continue;
        }
        let reloaded = result.unwrap();
        assert_eq!(reloaded.desc(), image.desc(), "{format}");
        assert_eq!(reloaded.bytes(), image.bytes(), "{format}");
    }
}

/// JPEG takes 8-bit mono and RGB only.
#[test]
fn jpeg_refuses_what_it_cannot_store() {
    for format in ColorFormat::ALL {
        let image = create_test_image(format, USize2::new(8, 8), 0);
        let result = encoded(&image, RasterFormat::Jpeg);
        if format == ColorFormat::MONO_U8 || format == ColorFormat::RGB_U8 {
            result.unwrap();
        } else {
            assert!(
                matches!(result, Err(CodecError::Unstorable { format: RasterFormat::Jpeg, color_format }) if color_format == format),
                "{format}"
            );
        }
    }
}

/// A mono-with-alpha PNG has no format of its own; it reads as RGBA with its alpha.
#[test]
fn mono_alpha_png_widens_to_rgba() {
    let mut png = Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut png,
        &[10, 200, 30, 40],
        2,
        1,
        image::ColorType::La8,
        image::ImageFormat::Png,
    )
    .unwrap();
    png.set_position(0);
    let reloaded = RasterFormat::Png.decode(png, u64::MAX).unwrap();
    assert_eq!(
        reloaded.desc(),
        InterleavedDesc::new(USize2::new(2, 1), ColorFormat::RGBA_U8)
    );
    assert_eq!(reloaded.bytes(), &[10, 10, 10, 200, 30, 30, 30, 40]);
}

/// A TIFF of a color or sample type no format holds is refused with the one it states: a
/// CMYK file and a mono file of `u32` samples.
#[test]
fn a_tiff_no_format_holds_is_refused() {
    fn tiff(write: impl FnOnce(&mut TiffEncoder<&mut Cursor<Vec<u8>>>)) -> CodecError {
        let mut file = Cursor::new(Vec::new());
        write(&mut TiffEncoder::new(&mut file).unwrap());
        file.set_position(0);
        RasterFormat::Tiff.decode(file, u64::MAX).unwrap_err()
    }
    let cmyk = tiff(|encoder| {
        encoder
            .write_image::<colortype::CMYK8>(1, 1, &[0, 0, 0, 0])
            .unwrap();
    });
    assert!(
        matches!(cmyk, CodecError::TiffColor(tiff::ColorType::CMYK(8))),
        "{cmyk}"
    );
    let mono32 = tiff(|encoder| {
        encoder
            .write_image::<colortype::Gray32>(1, 1, &[7])
            .unwrap();
    });
    assert!(
        matches!(mono32, CodecError::TiffSamples(TiffSampleType::U32)),
        "{mono32}"
    );
}

/// A TIFF written tag by tag.
#[derive(Clone, Copy)]
struct RawTiff<'a> {
    big_endian: bool,
    size: [u32; 2],
    bits: &'a [u16],
    compression: u16,
    photometric: u16,
    predictor: Option<u16>,
    /// The size of a tile, `None` for a file of strips as tall as the image.
    tile: Option<[u32; 2]>,
    /// The bytes of each strip or tile, the last thing in the file.
    chunks: &'a [&'a [u8]],
    /// Whether each sample has a plane of its own.
    planar: bool,
    /// The `ExtraSamples` value of a pixel with one more sample than its photometric names.
    extra: Option<u16>,
    orientation: Option<u16>,
}

/// One black-is-zero `u8` pixel.
impl Default for RawTiff<'_> {
    fn default() -> Self {
        Self {
            big_endian: false,
            size: [1, 1],
            bits: &[8],
            compression: 1,
            photometric: 1,
            predictor: None,
            tile: None,
            chunks: &[&[0]],
            planar: false,
            extra: None,
            orientation: None,
        }
    }
}

impl RawTiff<'_> {
    fn file(self) -> Cursor<Vec<u8>> {
        const SHORT: u16 = 3;
        const LONG: u16 = 4;
        let short = |value: u32| {
            let value = u16::try_from(value).unwrap();
            if self.big_endian {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            }
        };
        let long = |value: u32| {
            if self.big_endian {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            }
        };
        let encoded = |kind: u16, values: &[u32]| -> Vec<u8> {
            match kind {
                SHORT => values.iter().flat_map(|&value| short(value)).collect(),
                _ => values.iter().flat_map(|&value| long(value)).collect(),
            }
        };
        let offsets = vec![0; self.chunks.len()];
        let byte_counts = self.chunks.iter().map(|chunk| chunk.len() as u32).collect();
        let mut entries: Vec<(u16, u16, Vec<u32>)> = vec![
            (256, LONG, vec![self.size[0]]),
            (257, LONG, vec![self.size[1]]),
            (
                258,
                SHORT,
                self.bits.iter().map(|&bits| bits.into()).collect(),
            ),
            (259, SHORT, vec![self.compression.into()]),
            (262, SHORT, vec![self.photometric.into()]),
            (277, SHORT, vec![self.bits.len() as u32]),
            (284, SHORT, vec![if self.planar { 2 } else { 1 }]),
        ];
        let offsets_tag = if let Some([width, height]) = self.tile {
            entries.extend([
                (322, LONG, vec![width]),
                (323, LONG, vec![height]),
                (324, LONG, offsets),
                (325, LONG, byte_counts),
            ]);
            324
        } else {
            entries.extend([
                (273, LONG, offsets),
                (278, LONG, vec![self.size[1]]),
                (279, LONG, byte_counts),
            ]);
            273
        };
        for (tag, value) in [
            (274, self.orientation),
            (317, self.predictor),
            (338, self.extra),
        ] {
            entries.extend(value.map(|value| (tag, SHORT, vec![value.into()])));
        }
        entries.sort_by_key(|&(tag, ..)| tag);

        // Values past four bytes go after the directory, then the chunks, whose offsets are known
        // once the entries' lengths are.
        let data_at = 8 + 2 + 12 * entries.len() + 4;
        let out_of_line_len: usize = entries
            .iter()
            .map(|(_, kind, values)| encoded(*kind, values).len())
            .filter(|&len| len > 4)
            .sum();
        let mut chunk_at = data_at + out_of_line_len;
        let offsets = entries.iter_mut().find(|(tag, ..)| *tag == offsets_tag);
        for (offset, chunk) in offsets.unwrap().2.iter_mut().zip(self.chunks) {
            *offset = chunk_at as u32;
            chunk_at += chunk.len();
        }

        let mut file = if self.big_endian { b"MM\0*" } else { b"II*\0" }.to_vec();
        file.extend(long(8));
        file.extend(short(entries.len() as u32));
        let mut out_of_line = Vec::new();
        for (tag, kind, values) in &entries {
            file.extend(short((*tag).into()));
            file.extend(short((*kind).into()));
            file.extend(long(values.len() as u32));
            let mut value = encoded(*kind, values);
            if value.len() > 4 {
                file.extend(long((data_at + out_of_line.len()) as u32));
                out_of_line.append(&mut value);
            } else {
                value.resize(4, 0);
                file.append(&mut value);
            }
        }
        file.extend([0; 4]);
        file.append(&mut out_of_line);
        for chunk in self.chunks {
            file.extend_from_slice(chunk);
        }
        Cursor::new(file)
    }

    fn decode(self) -> Result<InterleavedImage, CodecError> {
        RasterFormat::Tiff.decode(self.file(), u64::MAX)
    }
}

/// A TIFF whose samples are no format's is refused: a mono file of 12-bit samples, one of
/// 1-bit samples ten to a row, and a planar RGB file whose first plane alone the decoder
/// reads, 2 samples of the 6 a 2 × 1 RGB image has. An RGB file with a fourth sample of no
/// stated meaning reads, the decoder leaving that sample out.
#[test]
fn a_tiff_of_samples_no_format_lays_out_is_refused() {
    let twelve = RawTiff {
        size: [2, 1],
        bits: &[12],
        chunks: &[&[0x12, 0x34, 0x56]],
        ..RawTiff::default()
    };
    let twelve = twelve.decode().unwrap_err();
    assert!(matches!(twelve, CodecError::TiffBitDepth(12)), "{twelve}");
    let one = RawTiff {
        size: [10, 1],
        bits: &[1],
        chunks: &[&[0xAA, 0x80]],
        ..RawTiff::default()
    };
    let one = one.decode().unwrap_err();
    assert!(matches!(one, CodecError::TiffBitDepth(1)), "{one}");

    let planar = RawTiff {
        size: [2, 1],
        bits: &[8; 3],
        photometric: 2,
        planar: true,
        chunks: &[&[1, 2], &[3, 4], &[5, 6]],
        ..RawTiff::default()
    };
    let planar = planar.decode().unwrap_err();
    assert!(
        matches!(planar, CodecError::TiffLayout { desc, decoded: 2 } if desc.sample_count() == 6),
        "{planar}"
    );
    let extra = RawTiff {
        size: [2, 1],
        bits: &[8; 4],
        photometric: 2,
        chunks: &[&[1, 2, 3, 4, 5, 6, 7, 8]],
        extra: Some(0),
        ..RawTiff::default()
    };
    let extra = extra.decode().unwrap();
    assert_eq!(extra.desc().color_format(), ColorFormat::RGB_U8);
    assert_eq!(extra.bytes(), &[1, 2, 3, 5, 6, 7]);
}

/// A header stating more samples than the cap is refused before allocating, the cap one
/// byte short: a 4 × 2 RGB `u8` TIFF states 24 bytes, a 4 × 2 mono PNG or JPEG 8; each reads at
/// the cap. A TIFF of 2³¹ × 2³¹ RGBA pixels states 2⁶⁴ bytes, past what the count holds.
#[test]
fn a_header_past_the_cap_is_refused() {
    let refused = |format: RasterFormat, file: Cursor<Vec<u8>>, max_bytes| match format
        .decode(file, max_bytes)
        .unwrap_err()
    {
        CodecError::Oversized { stated, max_bytes } => [stated, max_bytes],
        error => panic!("{error}"),
    };
    let tiff = RawTiff {
        size: [4, 2],
        bits: &[8; 3],
        photometric: 2,
        chunks: &[&[7; 24]],
        ..RawTiff::default()
    };
    assert_eq!(refused(RasterFormat::Tiff, tiff.file(), 23), [24, 23]);
    RasterFormat::Tiff.decode(tiff.file(), 24).unwrap();

    let mono = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(4, 2), ColorFormat::MONO_U8),
        vec![9; 8],
    )
    .unwrap();
    for format in [RasterFormat::Png, RasterFormat::Jpeg] {
        let file = encoded(&mono, format).unwrap();
        assert_eq!(refused(format, file.clone(), 7), [8, 7]);
        format.decode(file, 8).unwrap();
    }

    let past = RawTiff {
        size: [1 << 31; 2],
        bits: &[8; 4],
        photometric: 2,
        chunks: &[&[0; 4]],
        extra: Some(2),
        ..RawTiff::default()
    };
    assert_eq!(
        refused(RasterFormat::Tiff, past.file(), 1 << 30),
        [u64::MAX, 1 << 30]
    );
}

/// The 2⁶⁰ bytes of a 2³⁰ × 2³⁰ mono `u8` file are more than any system gives, with no cap on the
/// samples. A tile's stored row is held to the cap as the samples are: 2³⁰ RGBA pixels of a tile
/// are 2³² bytes beside an image of 4. An orientation of 2⁴⁰ values is past the decoder's own
/// limits.
#[test]
fn a_file_that_states_more_memory_than_it_needs_is_refused() {
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    let decode = |file, max_bytes| RasterFormat::Tiff.decode(file, max_bytes).unwrap_err();
    let huge = RawTiff {
        size: [1 << 30; 2],
        ..RawTiff::default()
    };
    let huge = decode(huge.file(), u64::MAX);
    assert!(
        matches!(huge, CodecError::Unallocatable { stated } if stated == 1 << 60),
        "{huge}"
    );
    let wide_tile = RawTiff {
        bits: &[8; 4],
        photometric: 2,
        extra: Some(2),
        tile: Some([1 << 30, 16]),
        ..RawTiff::default()
    };
    let wide_tile = decode(wide_tile.file(), 1 << 30);
    assert!(
        matches!(
            wide_tile,
            CodecError::Oversized { stated, max_bytes } if [stated, max_bytes] == [1 << 32, 1 << 30]
        ),
        "{wide_tile}"
    );

    // A BigTIFF's directory entry: a tag, a type, a count and a value or an offset of 8 bytes.
    let entries: [(u16, u16, u64, u64); 9] = [
        (256, LONG, 1, 1),
        (257, LONG, 1, 1),
        (258, SHORT, 1, 8),
        (259, SHORT, 1, 1),
        (262, SHORT, 1, 1),
        (273, LONG, 1, 16),
        (274, SHORT, 1 << 40, 16),
        (278, LONG, 1, 1),
        (279, LONG, 1, 1),
    ];
    let mut file = b"II+\0\x08\0\0\0".to_vec();
    file.extend(16_u64.to_le_bytes());
    file.extend((entries.len() as u64).to_le_bytes());
    for (tag, kind, count, value) in entries {
        file.extend(tag.to_le_bytes());
        file.extend(kind.to_le_bytes());
        file.extend(count.to_le_bytes());
        file.extend(value.to_le_bytes());
    }
    file.extend([0; 8]);
    let many = decode(Cursor::new(file), u64::MAX);
    assert!(
        matches!(many, CodecError::Tiff(tiff::TiffError::LimitsExceeded)),
        "{many}"
    );
}

/// A strip cut by its last byte is refused by its end, one past the file's, and not decoded with a
/// neutral rest; the whole file loads.
#[test]
fn a_strip_past_the_end_of_the_file_is_refused() {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 100)
        .write_image(&[128; 64], 8, 8, ExtendedColorType::L8)
        .unwrap();
    let tiff = RawTiff {
        size: [8, 8],
        compression: 7,
        chunks: &[&jpeg],
        ..RawTiff::default()
    };
    let whole = tiff.file().into_inner();
    let read = |file: &[u8]| RasterFormat::Tiff.decode(Cursor::new(file), u64::MAX);
    assert_eq!(read(&whole).unwrap().bytes(), [128; 64]);
    let cut = read(&whole[..whole.len() - 1]).unwrap_err();
    let len = whole.len() as u64;
    assert!(
        matches!(
            cut,
            CodecError::TiffChunkRange { chunk: 0, end, file_len }
                if [end, file_len] == [len, len - 1]
        ),
        "{cut}"
    );
}

/// RGB with a fourth sample of no stated meaning is refused where the decoder misreads it: under a
/// predictor, and in tiles whose last reaches past the image, 17 pixels in tiles of 16. 32
/// pixels fill two tiles, and each row reads the first tile's 16 pixels, then the second's.
#[test]
fn extra_samples_are_refused_where_they_are_misread() {
    let rgb_and_one = RawTiff {
        bits: &[8; 4],
        photometric: 2,
        extra: Some(0),
        ..RawTiff::default()
    };
    let pixels = |first: u8| -> Vec<u8> {
        (0..=255)
            .flat_map(|pixel: u8| [first, pixel, 7, 99])
            .collect()
    };
    let (left, right) = (pixels(1), pixels(2));
    let tiles = [left.as_slice(), &right];
    let tiled = |width| RawTiff {
        size: [width, 2],
        tile: Some([16, 16]),
        chunks: &tiles,
        ..rgb_and_one
    };
    let predicted = RawTiff {
        size: [3, 1],
        predictor: Some(2),
        chunks: &[&[0; 12]],
        ..rgb_and_one
    };
    for (name, refused) in [("predictor", predicted), ("padded tile", tiled(17))] {
        let refused = refused.decode().unwrap_err();
        assert!(
            matches!(refused, CodecError::TiffExtraSamples { stored: 4, read: 3 }),
            "{name}: {refused}"
        );
    }
    let unpredicted = RawTiff {
        predictor: Some(1),
        ..predicted
    };
    assert_eq!(unpredicted.decode().unwrap().bytes(), [0; 9]);

    let expected: Vec<u8> = (0..2)
        .flat_map(|row| {
            [1, 2].into_iter().flat_map(move |first| {
                (0..16).flat_map(move |column| [first, row * 16 + column, 7])
            })
        })
        .collect();
    assert_eq!(tiled(32).decode().unwrap().bytes(), expected);
}

/// The bytes of an Exif block whose one entry is `orientation`.
fn exif(orientation: u16) -> Vec<u8> {
    let mut exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    exif.extend(orientation.to_le_bytes());
    exif.extend([0; 6]);
    exif
}

/// The eight values of the TIFF orientation tag, each saying where the file's first row and column
/// show, over a row of two pixels and a square of four; a value past them reads as the first, as
/// no tag does. A PNG and a JPEG state it in their Exif block.
#[test]
fn an_image_is_turned_as_its_file_says() {
    let decode = |orientation, size, pixels: &[u8]| {
        let tiff = RawTiff {
            size,
            chunks: &[pixels],
            orientation,
            ..RawTiff::default()
        };
        let image = tiff.decode().unwrap();
        let USize2 { width, height } = image.desc().size();
        ([width, height], image.into_bytes())
    };
    for (orientation, side, shown) in [
        (None, [2, 1], [7, 9]),
        (Some(1), [2, 1], [7, 9]),
        (Some(2), [2, 1], [9, 7]),
        (Some(3), [2, 1], [9, 7]),
        (Some(4), [2, 1], [7, 9]),
        (Some(6), [1, 2], [7, 9]),
        (Some(8), [1, 2], [9, 7]),
        (Some(9), [2, 1], [7, 9]),
    ] {
        assert_eq!(
            decode(orientation, [2, 1], &[7, 9]),
            (side, shown.to_vec()),
            "{orientation:?}"
        );
    }
    for (orientation, shown) in [
        (2, [2, 1, 4, 3]),
        (3, [4, 3, 2, 1]),
        (4, [3, 4, 1, 2]),
        (5, [1, 3, 2, 4]),
        (6, [3, 1, 4, 2]),
        (7, [4, 2, 3, 1]),
        (8, [2, 4, 1, 3]),
    ] {
        assert_eq!(
            decode(Some(orientation), [2, 2], &[1, 2, 3, 4]),
            ([2, 2], shown.to_vec()),
            "{orientation}"
        );
    }

    let mut png = Cursor::new(Vec::new());
    let mut encoder = PngEncoder::new(&mut png);
    encoder.set_exif_metadata(exif(6)).unwrap();
    encoder
        .write_image(&[7, 9], 2, 1, ExtendedColorType::L8)
        .unwrap();
    png.set_position(0);
    let shown = RasterFormat::Png.decode(png, u64::MAX).unwrap();
    assert_eq!(shown.desc().size(), USize2::new(1, 2));
    assert_eq!(shown.bytes(), [7, 9]);

    let mut jpeg = Cursor::new(Vec::new());
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, 100);
    encoder.set_exif_metadata(exif(6)).unwrap();
    encoder
        .write_image(&[128; 24 * 8], 24, 8, ExtendedColorType::L8)
        .unwrap();
    jpeg.set_position(0);
    let shown = RasterFormat::Jpeg.decode(jpeg, u64::MAX).unwrap();
    assert_eq!(shown.desc().size(), USize2::new(8, 24));
}

/// Color a TIFF stores multiplied by its alpha is divided by it: 64 · 255 / 128 = 127.5, to the
/// even 128, 32 · 255 / 128 = 63.75, to 64; 200 over an alpha of 100 saturates; no alpha leaves no
/// color. Straight alpha, or a fourth sample with no tag, stays.
#[test]
fn premultiplied_color_is_read_as_straight() {
    let read = |extra, pixel: [u8; 4]| {
        let tiff = RawTiff {
            bits: &[8; 4],
            photometric: 2,
            chunks: &[&pixel],
            extra,
            ..RawTiff::default()
        };
        tiff.decode().unwrap().into_bytes()
    };
    for (stored, straight) in [
        ([64, 32, 0, 128], [128, 64, 0, 128]),
        ([200, 0, 0, 100], [255, 0, 0, 100]),
        ([9, 9, 9, 0], [0, 0, 0, 0]),
        ([5, 6, 7, 255], [5, 6, 7, 255]),
    ] {
        assert_eq!(read(Some(1), stored), straight, "{stored:?}");
        assert_eq!(read(Some(2), stored), stored, "{stored:?}");
        assert_eq!(read(None, stored), stored, "{stored:?}");
    }

    // 0.25 / 0.5 = 0.5, and past full scale an `f32` keeps its value: 1.5 / 0.5 = 3.
    let mut file = Cursor::new(Vec::new());
    let mut tiff = TiffEncoder::new(&mut file).unwrap();
    let mut image = tiff.new_image::<colortype::RGBA32Float>(1, 1).unwrap();
    image
        .encoder()
        .write_tag(Tag::ExtraSamples, &[ExtraSamples::AssociatedAlpha][..])
        .unwrap();
    image.write_data(&[0.25, 1.5, 0.0, 0.5]).unwrap();
    file.set_position(0);
    let straight = RasterFormat::Tiff.decode(file, u64::MAX).unwrap();
    let samples: &[f32] = bytemuck::cast_slice(straight.bytes());
    assert_eq!(samples, [0.5, 3.0, 0.0, 0.5]);
}

/// A big-endian 16-bit sample of bytes 1, 2 is 258, and a file whose zero is white reads with its
/// zero black. LZW and Deflate give the samples of the plain file.
#[test]
fn a_tiff_reads_the_same_however_it_is_stored() {
    let big = RawTiff {
        big_endian: true,
        bits: &[16],
        chunks: &[&[1, 2]],
        ..RawTiff::default()
    };
    let big = big.decode().unwrap();
    assert_eq!(big.desc().color_format(), ColorFormat::MONO_U16);
    assert_eq!(big.bytes(), 258_u16.to_ne_bytes());
    let white_is_zero = RawTiff {
        size: [2, 1],
        photometric: 0,
        chunks: &[&[0, 255]],
        ..RawTiff::default()
    };
    assert_eq!(white_is_zero.decode().unwrap().bytes(), [255, 0]);

    let image = create_test_image(ColorFormat::RGB_U16, USize2::new(17, 5), 3);
    for (name, compression) in [
        ("LZW", Compression::Lzw),
        ("Deflate", Compression::Deflate(DeflateLevel::default())),
    ] {
        let mut file = Cursor::new(Vec::new());
        TiffEncoder::new(&mut file)
            .unwrap()
            .with_compression(compression)
            .write_image::<colortype::RGB16>(17, 5, bytemuck::cast_slice(image.bytes()))
            .unwrap();
        file.set_position(0);
        let read = RasterFormat::Tiff.decode(file, u64::MAX).unwrap();
        assert_eq!(read.bytes(), image.bytes(), "{name}");
    }
}

/// A file cut to half its bytes is refused in each format, and does not read as a picture with a
/// blank rest. A JPEG that lacks its end marker alone, the last two bytes, holds the whole
/// picture and reads; cut further, it is refused as soon as a pixel would differ.
#[test]
fn a_cut_file_is_refused() {
    let image = create_test_image(ColorFormat::RGB_U8, USize2::new(64, 64), 3);
    for format in RasterFormat::ALL {
        let whole = encoded(&image, format).unwrap().into_inner();
        format
            .decode(Cursor::new(whole.as_slice()), u64::MAX)
            .unwrap();
        let half = Cursor::new(&whole[..whole.len() / 2]);
        assert!(format.decode(half, u64::MAX).is_err(), "{format}");
    }
    let jpeg = encoded(&image, RasterFormat::Jpeg).unwrap().into_inner();
    let (rest, end) = jpeg.split_at(jpeg.len() - 2);
    assert_eq!(end, [0xFF, 0xD9], "the end marker");
    let read = |file: &[u8]| RasterFormat::Jpeg.decode(Cursor::new(file), u64::MAX);
    let picture = read(&jpeg).unwrap();
    assert_eq!(read(rest).unwrap().bytes(), picture.bytes());
    for cut in 1..64 {
        if let Ok(shown) = read(&rest[..rest.len() - cut]) {
            assert_eq!(shown.bytes(), picture.bytes(), "{cut} bytes short");
        }
    }
    assert!(read(&rest[..rest.len() - 4]).is_err());
}

/// The fourth sample of an RGBA file is stated to be straight alpha, and no other file states an
/// extra sample.
#[test]
fn a_tiff_says_what_its_fourth_sample_is() {
    for format in ColorFormat::ALL {
        let image = create_test_image(format, USize2::new(2, 2), 3);
        let mut decoder = Decoder::new(encoded(&image, RasterFormat::Tiff).unwrap()).unwrap();
        let extra = decoder
            .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)
            .unwrap();
        assert_eq!(extra, format.has_alpha().then(|| vec![2]), "{format}");
    }
}

/// 2³² − 1 − 2²⁰ = 4 293 918 719 bytes of samples are the most a classic TIFF takes; a BigTIFF
/// reads back the same.
#[test]
fn a_tiff_past_32_bit_offsets_is_a_big_one() {
    assert!(!codec::needs_big_tiff(4_293_918_719));
    assert!(codec::needs_big_tiff(4_293_918_720));
    let image = create_test_image(ColorFormat::RGBA_U16, USize2::new(2, 2), 3);
    let mut file = Cursor::new(Vec::new());
    codec::write_strips::<colortype::RGBA16, _, _>(
        TiffEncoder::new_big(&mut file).unwrap(),
        &image,
    )
    .unwrap();
    assert_eq!(file.get_ref()[2], 43, "BigTIFF's version");
    file.set_position(0);
    let read = RasterFormat::Tiff.decode(file, u64::MAX).unwrap();
    assert_eq!(read.desc(), image.desc());
    assert_eq!(read.bytes(), image.bytes());
}

/// A JPEG's quantization table is its quality's: at 85 the one the encoder writes for 85, and not
/// the one for 75. A PNG has no quality.
#[test]
fn a_quality_reaches_the_jpeg_alone() {
    let image = create_test_image(ColorFormat::RGB_U8, USize2::new(16, 16), 3);
    let save = |format: RasterFormat, quality| {
        let mut file = Cursor::new(Vec::new());
        format
            .encode(&image, JpegQuality::new(quality), &mut file)
            .unwrap();
        file.into_inner()
    };
    // The 64 steps follow the marker, the segment's length and the table's index.
    let first_table = |jpeg: &[u8]| -> Vec<u8> {
        let marker = jpeg.windows(2).position(|pair| pair == [0xFF, 0xDB]);
        jpeg[marker.unwrap() + 5..][..64].to_vec()
    };
    let of_encoder = |quality| {
        let mut file = Vec::new();
        JpegEncoder::new_with_quality(&mut file, quality)
            .write_image(image.bytes(), 16, 16, ExtendedColorType::Rgb8)
            .unwrap();
        first_table(&file)
    };
    let at_85 = first_table(&save(RasterFormat::Jpeg, 85));
    assert_eq!(at_85, of_encoder(85));
    assert_ne!(at_85, of_encoder(75));
    assert_eq!(save(RasterFormat::Png, 1), save(RasterFormat::Png, 100));
}

/// A file that takes no more than its first byte: the whole of a 1 × 1 PNG waits in the buffer, so
/// the write that fails is the last, and it is the save's error.
#[test]
fn a_failed_last_write_fails_the_save() {
    struct Full(Cursor<Vec<u8>>);
    impl Write for Full {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0.get_ref().is_empty() {
                self.0.write(&bytes[..1])
            } else {
                Err(io::Error::from(io::ErrorKind::StorageFull))
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Full {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }
    let image = create_test_image(ColorFormat::MONO_U8, USize2::new(1, 1), 3);
    let mut full = Full(Cursor::new(Vec::new()));
    let error = RasterFormat::Png
        .encode(&image, JpegQuality::default(), &mut full)
        .unwrap_err();
    assert!(
        matches!(&error, CodecError::Write(error) if error.kind() == io::ErrorKind::StorageFull),
        "{error:?}"
    );
}
