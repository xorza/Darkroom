//! Camera files made in code whose decoders LibRaw splits over threads, each of compressed strips the
//! caller gives: whatever their bytes, they decode to some samples.

use crate::internals::synthetic_dng::{self, Field, Kind};

const fn be16(value: usize) -> [u8; 2] {
    (value as u16).to_be_bytes()
}

const fn be32(value: usize) -> [u8; 4] {
    (value as u32).to_be_bytes()
}

/// The rows of a compressed RAF's line, which its decoder takes at once.
const RAF_LINE_ROWS: usize = 6;
const RAF_LINES: usize = 8;
/// The columns of a compressed RAF's strip.
const RAF_STRIP_WIDTH: usize = 768;

/// A lossless compressed X-Trans RAF of 14 bits, 48 rows high, a strip of 768 columns for each of
/// `strips`, its compressed bytes.
pub fn fuji_raf(strips: &[Vec<u8>]) -> Vec<u8> {
    const EXIF: usize = 172;
    let (width, height) = (RAF_STRIP_WIDTH * strips.len(), RAF_LINE_ROWS * RAF_LINES);
    let exif =
        synthetic_dng::directory(&[Field::text(271, "FUJIFILM"), Field::text(272, "Synthetic")]);

    let mut data = vec![b'I', b'S', 1, 16, 14];
    data.extend(
        [height, width, width, RAF_STRIP_WIDTH]
            .into_iter()
            .flat_map(be16),
    );
    data.push(strips.len() as u8);
    data.extend(be16(RAF_LINES));
    data.extend(strips.iter().flat_map(|strip| be32(strip.len())));
    data.resize(data.len().next_multiple_of(16), 0);
    data.extend(strips.iter().flatten());

    // The preview stands empty: its Exif, 12 bytes in, names the maker.
    let mut out = b"FUJIFILM".to_vec();
    out.resize(84, 0);
    let samples = EXIF + exif.len();
    for place in [EXIF - 12, 0, 120, 12, samples, data.len()] {
        out.extend(be32(place));
    }
    out.resize(120, 0);
    // The one entry of the sensor's directory: its height and width.
    out.extend(be32(1));
    out.extend([0x100, 4, height, width].into_iter().flat_map(be16));
    out.resize(EXIF, 0);
    out.extend(exif);
    out.extend(data);
    out
}

/// How a CR3's planes make its samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cr3Encoding {
    /// Each plane is a color of the mosaic.
    Direct = 0,
    /// The four planes make each sample together, in a pass after they are decoded.
    Mixed = 3,
}

/// An RGGB CR3 of 14 bits, 96 × 64, no wavelet, its four `planes` of 48 × 32 their compressed bytes.
pub fn canon_cr3(encoding: Cr3Encoding, planes: &[Vec<u8>; 4]) -> Vec<u8> {
    const WIDTH: usize = 96;
    const HEIGHT: usize = 64;
    const CANON: [u8; 16] = [
        0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a,
        0x48,
    ];
    let atom =
        |name: &[u8; 4], content: &[u8]| [&be32(8 + content.len())[..], name, content].concat();

    // The one tile's header, then a plane's and its one band's for each plane.
    let bytes = planes.iter().map(Vec::len).sum();
    let mut header = [&[0xff, 0x01, 0, 8][..], &be32(bytes), &[0; 4]].concat();
    for (idx, plane) in planes.iter().enumerate() {
        header.extend([0xff, 0x02, 0, 8]);
        header.extend(be32(plane.len()));
        header.extend([(idx as u8) << 4, 0, 0, 0]);
        header.extend([0xff, 0x03, 0, 8]);
        header.extend(be32(plane.len()));
        header.extend([0; 4]);
    }
    let sample = [header.clone(), planes.concat()].concat();

    let mut codec = [&[0; 4][..], &[1, 0, 0, 0]].concat();
    codec.extend([WIDTH, HEIGHT, WIDTH, HEIGHT].into_iter().flat_map(be32));
    codec.extend([14, 4 << 4, (encoding as u8) << 4, 0]);
    codec.extend(be32(header.len()));
    codec.resize(60, 0);
    let exif =
        synthetic_dng::directory(&[Field::text(271, "Canon"), Field::text(272, "Synthetic")]);
    // The atoms up to the samples, whose length does not depend on where they say the samples start.
    let front = |samples: usize| {
        let entry = atom(b"CRAW", &[&[0; 82][..], &atom(b"CMP1", &codec)].concat());
        let table = [
            atom(b"stsd", &[&[0; 4][..], &be32(1), &entry].concat()),
            atom(
                b"stsz",
                &[&[0; 4][..], &be32(sample.len()), &be32(1)].concat(),
            ),
            atom(
                b"co64",
                &[&[0; 4][..], &be32(1), &be32(0), &be32(samples)].concat(),
            ),
        ]
        .concat();
        let media = [
            atom(b"hdlr", &[&[0; 8][..], b"vide"].concat()),
            atom(b"minf", &atom(b"stbl", &table)),
        ]
        .concat();
        let movie = [
            atom(b"uuid", &[&CANON[..], &atom(b"CMT1", &exif)].concat()),
            atom(b"trak", &atom(b"mdia", &media)),
        ]
        .concat();
        [atom(b"ftyp", b"crx \0\0\0\x01"), atom(b"moov", &movie)].concat()
    };
    let samples = front(0).len() + 8;
    [front(samples), atom(b"mdat", &sample)].concat()
}

/// A Panasonic v8 RW2 of 14 bits, 32 rows high, a stripe of 64 columns for each of `stripes`, its
/// compressed bytes.
pub fn panasonic_rw2(stripes: &[Vec<u8>]) -> Vec<u8> {
    const STRIPE_WIDTH: usize = 64;
    const HEIGHT: usize = 32;
    /// The length and the code of the symbols 0, 1 and 2, of that many bits of difference each.
    const CODES: [[u32; 2]; 3] = [[1, 0], [2, 2], [2, 3]];
    let count = stripes.len();
    // A count, then that many values of `size` bytes, in a field of `len`.
    let table = |tag: u16, len: usize, size: usize, values: &[u32]| {
        let mut bytes = (values.len() as u16).to_le_bytes().to_vec();
        bytes.extend(
            values
                .iter()
                .flat_map(|value| value.to_le_bytes().into_iter().take(size)),
        );
        bytes.resize(len, 0);
        Field::new(tag, Kind::Undefined, bytes.into_iter().map(u32::from))
    };
    let mut codes = [[0u32; 2]; 17];
    codes[..CODES.len()].copy_from_slice(&CODES);
    let codes = codes.map(|[len, code]| len | (code << 16));
    let front = |samples: usize| {
        let short = |tag: u16, value: usize| Field::new(tag, Kind::Short, [value as u32]);
        let offsets: Vec<u32> = stripes
            .iter()
            .scan(samples, |at, stripe| {
                let offset = *at as u32;
                *at += stripe.len();
                Some(offset)
            })
            .collect();
        let bits: Vec<u32> = stripes
            .iter()
            .map(|stripe| 8 * stripe.len() as u32)
            .collect();
        let lefts: Vec<u32> = (0..count).map(|idx| (idx * STRIPE_WIDTH) as u32).collect();
        let mut fields = vec![
            Field::new(0x01, Kind::Undefined, b"0110".map(u32::from)),
            short(0x02, count * STRIPE_WIDTH),
            short(0x03, HEIGHT),
            short(0x09, 1),
            short(0x0a, 14),
            short(0x2d, 8),
            short(0x3b, 0xffff),
        ];
        fields.extend((0x3c..=0x3f).map(|tag| short(tag, 1000)));
        fields.extend([
            table(0x40, 70, 4, &codes),
            table(0x41, 36, 2, &[0; 17]),
            short(0x42, count),
            table(0x44, 50, 4, &offsets),
            table(0x45, 50, 4, &lefts),
            table(0x46, 50, 4, &bits),
            table(0x47, 26, 2, &vec![STRIPE_WIDTH as u32; count]),
            table(0x48, 26, 2, &vec![HEIGHT as u32; count]),
            Field::text(0x10f, "Panasonic"),
            Field::text(0x110, "Synthetic"),
            Field::new(0x118, Kind::Long, [samples as u32]),
        ]);
        let mut out = synthetic_dng::directory(&fields);
        // The mark of an RW2, in place of a TIFF's 42.
        out[2] = 0x55;
        out
    };
    let samples = front(0).len();
    [front(samples), stripes.concat()].concat()
}
