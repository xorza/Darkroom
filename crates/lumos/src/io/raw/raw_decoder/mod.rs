//! [`RawDecoder`]: the decoder LibRaw chose for a file, as far as lumos treats decoders apart.

use libraw::CodecFacts;

/// The decoder LibRaw chose for a file at identify, as far as lumos treats decoders apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RawDecoder {
    /// A codec that quantizes past one ADU, by steps LibRaw's `curve` does not state: Canon's
    /// wavelet C-RAW, Fuji's lossy RAF, Panasonic's but its packed one, Samsung's third.
    Lossy,
    /// A Phase One IIQ: LibRaw subtracts its black and per-row and per-column corrections only in
    /// its own processing.
    PhaseOne,
    /// A floating-point DNG, which LibRaw converts to 16-bit integers on unpack, clamping
    /// negatives to 0 and truncating the rest.
    FloatingPoint,
    /// A decoder that settles the mosaic's `filters` while decoding, after the identify a header
    /// read stops at: the Nokia sensor dumps.
    FiltersAtDecode,
    Other,
}

impl RawDecoder {
    /// The decoder `facts` describe. A CR3 is lossy wherever it is wavelet-coded, of the lossy
    /// type, or its coding cannot be read: an unknown step is not one ADU.
    pub(super) fn classify(facts: CodecFacts<'_>) -> Self {
        if facts.floating_point {
            return Self::FloatingPoint;
        }
        let lossy = match facts.name {
            b"crxLoadRaw()" => facts
                .crx
                .is_none_or(|coding| coding.enc_type == 3 || coding.image_levels > 0),
            b"fuji_compressed_load_raw()" => !facts.fuji_lossless,
            // `RawFormat` 5 packs the samples whole.
            b"panasonic_load_raw()" => facts.panasonic_encoding != 5,
            b"panasonicC6_load_raw()" | b"panasonicC8_load_raw()" | b"samsung3_load_raw()" => true,
            b"phase_one_load_raw()" | b"phase_one_load_raw_c()" | b"phase_one_load_raw_s()" => {
                return Self::PhaseOne;
            }
            b"nokia_load_raw()" => return Self::FiltersAtDecode,
            _ => false,
        };
        if lossy { Self::Lossy } else { Self::Other }
    }
}

#[cfg(test)]
mod tests;
