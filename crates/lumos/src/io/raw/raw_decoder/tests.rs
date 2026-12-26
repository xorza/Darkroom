use libraw::CrxCoding;

use crate::io::raw::raw_decoder::*;

/// Each decoder name LibRaw reports names its case: a CR3 lossy when wavelet-coded, of type 3, or of
/// a coding no track states; a compressed RAF lossy unless its header says lossless; a Panasonic by
/// its `RawFormat`; any of the three Phase One loaders one case; the decoder that sets `filters` as
/// it runs another; and a float file float whatever its decoder.
#[test]
fn a_decoder_classifies_by_its_name_and_codec() {
    let facts = |name: &'static [u8]| CodecFacts {
        name,
        floating_point: false,
        fuji_lossless: false,
        panasonic_encoding: 0,
        crx: None,
    };
    let crx = |enc_type, image_levels| CodecFacts {
        crx: Some(CrxCoding {
            enc_type,
            image_levels,
        }),
        ..facts(b"crxLoadRaw()")
    };
    let panasonic = |panasonic_encoding| CodecFacts {
        panasonic_encoding,
        ..facts(b"panasonic_load_raw()")
    };
    for (case, decoder) in [
        (crx(0, 0), RawDecoder::Other),
        (crx(1, 0), RawDecoder::Other),
        (crx(0, 3), RawDecoder::Lossy),
        (crx(3, 0), RawDecoder::Lossy),
        (facts(b"crxLoadRaw()"), RawDecoder::Lossy),
        (
            CodecFacts {
                fuji_lossless: true,
                ..facts(b"fuji_compressed_load_raw()")
            },
            RawDecoder::Other,
        ),
        (facts(b"fuji_compressed_load_raw()"), RawDecoder::Lossy),
        (panasonic(4), RawDecoder::Lossy),
        (panasonic(5), RawDecoder::Other),
        (facts(b"panasonicC6_load_raw()"), RawDecoder::Lossy),
        (facts(b"panasonicC7_load_raw()"), RawDecoder::Other),
        (facts(b"panasonicC8_load_raw()"), RawDecoder::Lossy),
        (facts(b"samsung3_load_raw()"), RawDecoder::Lossy),
        (facts(b"samsung_load_raw()"), RawDecoder::Other),
        (facts(b"phase_one_load_raw()"), RawDecoder::PhaseOne),
        (facts(b"phase_one_load_raw_c()"), RawDecoder::PhaseOne),
        (facts(b"phase_one_load_raw_s()"), RawDecoder::PhaseOne),
        (facts(b"nokia_load_raw()"), RawDecoder::FiltersAtDecode),
        (facts(b"lossless_dng_load_raw()"), RawDecoder::Other),
        (
            CodecFacts {
                floating_point: true,
                ..facts(b"deflate_dng_load_raw()")
            },
            RawDecoder::FloatingPoint,
        ),
    ] {
        assert_eq!(
            RawDecoder::classify(case),
            decoder,
            "{} at {}",
            String::from_utf8_lossy(case.name),
            case.panasonic_encoding
        );
    }
}
