//! Camera files made in code, for what LibRaw reads through one decoder alone: DNG files of 16-bit
//! samples, black 0, white 65535, and a Sony ARW.

use common::USize2;

const HEADER_BYTES: usize = 8;
const COMPRESSION: u16 = 259;
const STRIP_OFFSETS: u16 = 273;
const TILE_OFFSETS: u16 = 324;

/// Whose file a directory is written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Container {
    Dng,
    SonyArw,
}

/// A TIFF field type and the bytes one value of it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Byte = 1,
    Ascii = 2,
    Short = 3,
    Long = 4,
    Undefined = 7,
}

impl Kind {
    const fn bytes(self) -> usize {
        match self {
            Self::Byte | Self::Ascii | Self::Undefined => 1,
            Self::Short => 2,
            Self::Long => 4,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Field {
    tag: u16,
    kind: Kind,
    values: Vec<u32>,
}

impl Field {
    pub(crate) fn new(tag: u16, kind: Kind, values: impl IntoIterator<Item = u32>) -> Self {
        Self {
            tag,
            kind,
            values: values.into_iter().collect(),
        }
    }

    pub(crate) fn text(tag: u16, text: &str) -> Self {
        Self::new(tag, Kind::Ascii, text.bytes().chain([0]).map(u32::from))
    }

    fn to_bytes(&self) -> Vec<u8> {
        self.values
            .iter()
            .flat_map(|value| value.to_le_bytes().into_iter().take(self.kind.bytes()))
            .collect()
    }

    /// The bytes the field takes past its entry, whole words of them; a value of up to four bytes
    /// sits in the entry itself.
    const fn beside(&self) -> usize {
        let bytes = self.values.len() * self.kind.bytes();
        if bytes > 4 {
            bytes.next_multiple_of(4)
        } else {
            0
        }
    }
}

/// A linear DNG, three samples a pixel and no mosaic, of `size` pixels of `color`, uncompressed.
pub fn linear(size: USize2, color: [u16; 3]) -> Vec<u8> {
    let samples = (0..size.pixel_count())
        .flat_map(|_| color)
        .flat_map(u16::to_le_bytes)
        .collect();
    file(
        size,
        vec![
            Field::new(258, Kind::Short, [16; 3]),
            Field::new(COMPRESSION, Kind::Short, [1]),
            Field::new(262, Kind::Short, [34_892]),
            Field::new(277, Kind::Short, [3]),
            Field::new(278, Kind::Long, [size.height as u32]),
            Field::new(50_714, Kind::Short, [0; 3]),
            Field::new(50_717, Kind::Long, [65_535; 3]),
        ],
        STRIP_OFFSETS,
        &[samples],
        Container::Dng,
    )
}

/// A Sony ARW 2 of `size` photosites, a byte each, every sample 0.
pub fn sony_arw2(size: USize2) -> Vec<u8> {
    file(
        size,
        vec![
            Field::new(258, Kind::Short, [12]),
            Field::new(COMPRESSION, Kind::Short, [32_767]),
            Field::new(262, Kind::Short, [32_803]),
            Field::new(277, Kind::Short, [1]),
            Field::new(278, Kind::Long, [size.height as u32]),
        ],
        STRIP_OFFSETS,
        &[vec![0; size.pixel_count()]],
        Container::SonyArw,
    )
}

/// An RGGB DNG of lossless JPEG tiles of `tile` pixels side by side, each holding one of `values`
/// throughout; one value makes a file of one strip, whose offset the file states in place.
pub fn lossless_jpeg(tile: USize2, values: &[u16]) -> Vec<u8> {
    let streams: Vec<_> = values
        .iter()
        .map(|&value| lossless_jpeg_stream(tile, value))
        .collect();
    let mut fields = vec![
        Field::new(258, Kind::Short, [16]),
        Field::new(COMPRESSION, Kind::Short, [7]),
        Field::new(262, Kind::Short, [32_803]),
        Field::new(277, Kind::Short, [1]),
        Field::new(33_421, Kind::Short, [2, 2]),
        Field::new(33_422, Kind::Byte, [0, 1, 1, 2]),
        Field::new(50_714, Kind::Short, [0]),
        Field::new(50_717, Kind::Long, [65_535]),
    ];
    let offsets = if streams.len() == 1 {
        fields.push(Field::new(278, Kind::Long, [tile.height as u32]));
        STRIP_OFFSETS
    } else {
        fields.push(Field::new(322, Kind::Long, [tile.width as u32]));
        fields.push(Field::new(323, Kind::Long, [tile.height as u32]));
        TILE_OFFSETS
    };
    let size = USize2::new(tile.width * values.len(), tile.height);
    file(size, fields, offsets, &streams, Container::Dng)
}

/// `chunks` of samples behind one directory of `fields` and those every file of its `container`
/// states, the offsets of the chunks under the tag `offsets` and their lengths under the length tag
/// that pairs with it.
fn file(
    size: USize2,
    mut fields: Vec<Field>,
    offsets: u16,
    chunks: &[Vec<u8>],
    container: Container,
) -> Vec<u8> {
    let make = match container {
        Container::Dng => "Synthetic",
        Container::SonyArw => "SONY",
    };
    let lengths = if offsets == TILE_OFFSETS { 325 } else { 279 };
    fields.extend([
        Field::new(254, Kind::Long, [0]),
        Field::new(256, Kind::Long, [size.width as u32]),
        Field::new(257, Kind::Long, [size.height as u32]),
        Field::text(271, make),
        Field::text(272, "Synthetic"),
        Field::new(offsets, Kind::Long, chunks.iter().map(|_| 0)),
        Field::new(
            lengths,
            Kind::Long,
            chunks.iter().map(|chunk| chunk.len() as u32),
        ),
    ]);
    if container == Container::Dng {
        fields.extend([
            Field::new(50_706, Kind::Byte, [1, 4, 0, 0]),
            Field::text(50_708, "Synthetic"),
        ]);
    }
    fields.sort_by_key(|field| field.tag);
    let beside = HEADER_BYTES + 2 + 12 * fields.len() + 4;
    let samples = beside + fields.iter().map(Field::beside).sum::<usize>();
    let mut at = samples as u32;
    let field = fields
        .iter_mut()
        .find(|field| field.tag == offsets)
        .expect("the offsets are among the fields");
    for (offset, chunk) in field.values.iter_mut().zip(chunks) {
        *offset = at;
        at += chunk.len() as u32;
    }

    let mut out = directory(&fields);
    assert_eq!(out.len(), samples);
    out.extend(chunks.iter().flatten());
    out
}

/// A little-endian TIFF of one directory of `fields`, in tag order, and no samples.
pub(crate) fn directory(fields: &[Field]) -> Vec<u8> {
    let beside = HEADER_BYTES + 2 + 12 * fields.len() + 4;
    let mut out = b"II*\0\x08\0\0\0".to_vec();
    out.extend((fields.len() as u16).to_le_bytes());
    let mut values = Vec::new();
    for field in fields {
        out.extend(field.tag.to_le_bytes());
        out.extend((field.kind as u16).to_le_bytes());
        out.extend((field.values.len() as u32).to_le_bytes());
        let mut bytes = field.to_bytes();
        if field.beside() == 0 {
            bytes.resize(4, 0);
            out.extend(bytes);
        } else {
            out.extend(((beside + values.len()) as u32).to_le_bytes());
            bytes.resize(field.beside(), 0);
            values.extend(bytes);
        }
    }
    out.extend([0; 4]);
    out.extend(values);
    out
}

/// A lossless JPEG (ITU T.81, process 14) of `size` samples of 16 bits, each `value`: every one is
/// predicted from the one to its left, so the first alone differs, from the 32768 it is predicted
/// as.
fn lossless_jpeg_stream(size: USize2, value: u16) -> Vec<u8> {
    let difference = i32::from(value) - 0x8000;
    let category = 32 - difference.unsigned_abs().leading_zeros();
    assert!(category < 16, "a difference of 16 bits has no extra bits");
    let [high, wide] = [size.height, size.width].map(|side| (side as u16).to_be_bytes());
    let mut out = vec![0xff, 0xd8];
    // Seventeen categories: a 5-bit code for each but the last, which no stream holds. Its 16 bits
    // make a reader look as far ahead as a camera's table does.
    out.extend([0xff, 0xc4, 0, 2 + 1 + 16 + 17, 0, 0, 0, 0, 0, 16]);
    out.extend([0; 10]);
    out.push(1);
    out.extend(0..17);
    out.extend([
        0xff, 0xc3, 0, 11, 16, high[0], high[1], wide[0], wide[1], 1, 1, 0x11, 0,
    ]);
    out.extend([0xff, 0xda, 0, 8, 1, 1, 0, 1, 0, 0]);

    let mut bits: Vec<bool> = Vec::new();
    let mut push = |value: u32, count: u32| {
        bits.extend((0..count).rev().map(|at| (value >> at) & 1 == 1));
    };
    push(category, 5);
    // A negative difference is written less one, in its low bits.
    let written = difference - i32::from(difference < 0);
    push(written.cast_unsigned(), category);
    for _ in 1..size.pixel_count() {
        push(0, 5);
    }
    bits.resize(bits.len().next_multiple_of(8), true);
    for byte in bits.chunks(8) {
        let byte = byte
            .iter()
            .fold(0, |byte, &bit| (byte << 1) | u8::from(bit));
        out.push(byte);
        if byte == 0xff {
            out.push(0);
        }
    }
    out.extend([0xff, 0xd9]);
    out
}
