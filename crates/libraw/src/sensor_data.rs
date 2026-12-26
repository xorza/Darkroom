//! [`SensorData`]: where a file's sensor data lies, and whether the file holds all of it.
//!
//! LibRaw reports success for a file cut short wherever its decoder drops the count a read gives it.
//! So [`Libraw::unpack`](crate::Libraw::unpack) reads through an input that counts what is asked
//! past the end, and refuses a file by [`cut`]. Refused: a size per decoder, silent again for each
//! one left off the list; a throw from the input, as decoders look past a whole file's end; no
//! allowance, for the same reason. RawSpeed bounds its bit stream the same way
//! ([`BitStreamer`](https://github.com/darktable-org/rawspeed/blob/develop/src/librawspeed/bitstreams/BitStreamer.h)).
//!
//! Olympus and Panasonic files are checked by where their data ends, as their decoders read 64 KiB
//! and 16 KiB blocks whatever is left, so a whole file ends inside one. RawSpeed does both
//! ([`OrfDecoder`](https://github.com/darktable-org/rawspeed/blob/develop/src/librawspeed/decoders/OrfDecoder.cpp),
//! [`PanasonicV4Decompressor`](https://github.com/darktable-org/rawspeed/blob/develop/src/librawspeed/decompressors/PanasonicV4Decompressor.cpp)).

use std::ffi::{c_int, c_uint};

use common::USize2;

/// Where a file's sensor data lies and how its blocks are coded, as LibRaw's open settled it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SensorData {
    pub(crate) offset: i64,
    /// As the file states it, 0 where it states none.
    pub(crate) size: i64,
    pub(crate) panasonic_encoding: c_int,
    pub(crate) panasonic_bpp: c_int,
    /// Where a Panasonic block is split, 0 where it is stored in order.
    pub(crate) load_flags: c_uint,
}

/// The most bytes a decoder asks past the last one it needs: LibRaw's bit reader takes one byte a
/// call, uses at least one bit a call and peeks at most 25. A file cut by no more passes, a few
/// photosites of its last row wrong.
const LOOKAHEAD_BYTES: u64 = 24;

const PANASONIC_BLOCK_BYTES: u64 = 0x4000;

impl SensorData {
    /// Where the data of a decoder that reads whole blocks blindly ends, in a frame of `raw`
    /// photosites; `None` for any other decoder, whose reads are counted.
    pub(crate) fn stated_end(self, decoder: &[u8], raw: USize2) -> Option<u64> {
        let unsigned = |value: i64| u64::try_from(value).unwrap_or(0);
        let bytes = match decoder {
            b"olympus_load_raw()" => unsigned(self.size),
            b"panasonic_load_raw()" => self.panasonic_bytes(raw),
            _ => return None,
        };
        Some(unsigned(self.offset).saturating_add(bytes))
    }

    /// Encoding 5 packs 10 photosites of 12 bits, or 9 of 14, in 16 bytes, each row on its own; the
    /// earlier ones 14 photosites in 16 bytes, the rows run together.
    const fn panasonic_bytes(self, raw: USize2) -> u64 {
        let (width, height) = (raw.width as u64, raw.height as u64);
        let bytes = if self.panasonic_encoding == 5 {
            let packed = if self.panasonic_bpp == 12 { 10 } else { 9 };
            height * width.div_ceil(packed) * 16
        } else {
            height * width * 8 / 7
        };
        if self.load_flags == 0 {
            bytes
        } else {
            bytes.next_multiple_of(PANASONIC_BLOCK_BYTES)
        }
    }
}

/// Whether `missing` bytes asked past the end are more than a decoder's look-ahead.
pub(crate) const fn cut(missing: u64) -> bool {
    missing > LOOKAHEAD_BYTES
}

#[cfg(test)]
mod tests {
    use common::USize2;

    use crate::sensor_data::{SensorData, cut};

    /// From offset 100: Olympus by the size it states, or nothing past the offset; Panasonic by its
    /// frame, 28 × 2 photosites in 56 · 8 / 7 = 64 bytes, a split block rounding up to 16384;
    /// encoding 5's 20 × 2 in 2 rows of 2 blocks at 12 bits and of 3 at 14, 16 bytes each.
    #[test]
    fn the_blind_decoders_state_where_their_data_ends() {
        let data = |size, panasonic_encoding, panasonic_bpp, load_flags| SensorData {
            offset: 100,
            size,
            panasonic_encoding,
            panasonic_bpp,
            load_flags,
        };
        let olympus = b"olympus_load_raw()".as_slice();
        let panasonic = b"panasonic_load_raw()".as_slice();
        let (wide, narrow) = (USize2::new(28, 2), USize2::new(20, 2));
        for (decoder, data, raw, expected) in [
            (olympus, data(50, 0, 0, 0), wide, Some(150)),
            (olympus, data(0, 0, 0, 0), wide, Some(100)),
            (panasonic, data(0, 4, 12, 0), wide, Some(164)),
            (panasonic, data(0, 4, 12, 0x2008), wide, Some(16_484)),
            (panasonic, data(0, 5, 12, 0), narrow, Some(164)),
            (panasonic, data(0, 5, 14, 0), narrow, Some(196)),
            (b"sony_arw2_load_raw()", data(50, 0, 0, 0), wide, None),
        ] {
            assert_eq!(data.stated_end(decoder, raw), expected, "{data:?}");
        }
    }

    #[test]
    fn a_look_past_the_end_is_not_a_cut() {
        assert!(!cut(24));
        assert!(cut(25));
    }
}
