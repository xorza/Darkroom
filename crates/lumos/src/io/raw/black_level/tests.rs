use crate::image::flags::quality_flags::QualityFlags;
use crate::io::raw;
use crate::io::raw::black_level::{BlackLevel, DngLevels, FlagRule, LibrawBlack, Photosites};
use crate::io::raw::error::BlackLevelError;
use common::USize2;
use glam::USizeVec2;
use libraw::SensorLayout;

/// RGGB in LibRaw's `filters` word: (0, 0) red, (0, 1) and (1, 0) green, (1, 1) blue, the second
/// green read as channel 3.
const RGGB: u32 = 0x9494_9494;

/// libraw's `color.cblack`, every entry zero, on the heap: 16 KiB is too large for the stack.
fn no_black() -> Box<[u32; 4104]> {
    vec![0; 4104]
        .into_boxed_slice()
        .try_into()
        .expect("4104 entries")
}

fn reported(cblack: &[u32; 4104]) -> LibrawBlack<'_> {
    LibrawBlack {
        black: 0,
        cblack,
        maximum: 0,
        filters: RGGB,
        pattern_origin: USizeVec2::ZERO,
        dng: None,
        masked: [0; 8],
    }
}

fn level(libraw: &LibrawBlack<'_>) -> BlackLevel {
    BlackLevel::from_libraw(libraw).unwrap()
}

/// `adjust_bl`'s folds, by hand:
/// - scalar black 512 alone: every channel 512, span 16383 − 512;
/// - channels 10, 5, 15, 5 over 100: their least, 5, joins the common level, 105, leaving 5, 0,
///   10, 0;
/// - a 2×2 pattern 4, 8, 12, 16 on RGGB folds into R, G, G2, B as 4, 8, 12, 16, whose least joins
///   the common level: 200 + 4 = 204, channels 0, 4, 12, 8 (R, G, B, G2);
/// - a 1×1 pattern of 20 on X-Trans adds to every channel, then joins the common level: 276.
#[test]
fn the_folds_are_libraws() {
    let uniform = level(&LibrawBlack {
        black: 512,
        maximum: 16_383,
        ..reported(&no_black())
    });
    assert_eq!(uniform.common, 512.0);
    assert_eq!(uniform.channel, [0.0; 4]);
    assert_eq!(uniform.span(), 15_871.0);
    assert!(uniform.repeat.is_none());

    let mut cblack = no_black();
    cblack[..4].copy_from_slice(&[10, 5, 15, 5]);
    let per_channel = level(&LibrawBlack {
        black: 100,
        maximum: 4096,
        ..reported(&cblack)
    });
    assert_eq!(per_channel.common, 105.0);
    assert_eq!(per_channel.channel, [5.0, 0.0, 10.0, 0.0]);
    assert_eq!(per_channel.of_channel(2), 115.0);

    let mut cblack = no_black();
    cblack[4] = 2;
    cblack[5] = 2;
    cblack[6..10].copy_from_slice(&[4, 8, 12, 16]);
    let folded = level(&LibrawBlack {
        black: 200,
        maximum: 16_383,
        ..reported(&cblack)
    });
    assert_eq!(folded.common, 204.0);
    assert_eq!(folded.channel, [0.0, 4.0, 12.0, 8.0]);
    assert!(folded.repeat.is_none());

    let mut cblack = no_black();
    cblack[4] = 1;
    cblack[5] = 1;
    cblack[6] = 20;
    let xtrans = level(&LibrawBlack {
        black: 256,
        maximum: 4096,
        filters: 9,
        ..reported(&cblack)
    });
    assert_eq!(xtrans.common, 276.0);
    assert_eq!(xtrans.channel, [0.0; 4]);
}

/// A Canon-like frame, channel blacks 2047 + (1, 0, 2, 0) under a 3×2 spatial pattern, normalizes
/// each sample to the correctly rounded quotient of its integer sum. The black at a pixel is
/// `2047 + channel + pattern`; the channels' least, 0, and the pattern's least, 5, move to the
/// common level, 2052, so the span is `15000 − 2052 = 12948`. The quotient `(v − black) / 12948`
/// is taken in f64 and rounded once. Under a one-pixel margin, the pattern is anchored at the
/// visible area's first pixel.
#[test]
fn a_canon_black_level_is_exact_against_a_hand_sum() {
    let mut cblack = no_black();
    cblack[..4].copy_from_slice(&[1, 0, 2, 0]);
    cblack[4] = 2;
    cblack[5] = 3;
    cblack[6..12].copy_from_slice(&[5, 7, 9, 11, 13, 15]);
    let black = level(&LibrawBlack {
        black: 2047,
        maximum: 15_000,
        ..reported(&cblack)
    });
    assert_eq!(black.common, 2052.0);
    assert_eq!(black.span(), 12_948.0);
    let repeat = black.repeat.as_ref().unwrap();
    assert_eq!(repeat.size, USize2::new(3, 2));
    assert_eq!(&*repeat.values, &[0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);

    // Eight columns, past the six after which the channel's period of 2 and the pattern's of 3
    // repeat together, so a row's levels wrap once. A zero at visible (2, 1) has no measurement;
    // channel 0 saturates at 6000 ADU, which visible (0, 0) reads and (2, 0) misses by one.
    let layout = SensorLayout {
        raw: USize2::new(10, 5),
        active: USize2::new(8, 3),
        margin: USizeVec2::new(1, 1),
    };
    let mut raw: Vec<u16> = (0..layout.raw.pixel_count())
        .map(|idx| 2000 + (idx * 37 % 9000) as u16)
        .collect();
    raw[2 * 10 + 3] = 0;
    raw[10 + 1] = 6000;
    raw[10 + 3] = 5999;
    let channel = |x: usize, y: usize| [[0, 1], [3, 2]][y % 2][x % 2];
    let saturation = [6000.0, 1e9, 1e9, 1e9];
    let decoded = black.decode(
        &raw,
        layout,
        Photosites {
            channel,
            period: 2,
            rule: FlagRule {
                zero_is_bad: true,
                saturation,
            },
        },
    );
    let flags = decoded.flags.unwrap();
    for y in 0..3 {
        for x in 0..8 {
            let value = raw[(y + 1) * 10 + x + 1];
            let pattern = [5, 7, 9, 11, 13, 15][(y % 2) * 3 + x % 3];
            let integer_black = 2047 + [1, 0, 2, 0][channel(x, y)] + pattern;
            let expected = ((f64::from(value) - f64::from(integer_black)) / 12_948.0) as f32;
            assert_eq!(
                decoded.pixels[y * 8 + x].to_bits(),
                expected.to_bits(),
                "({x}, {y}): {value} over black {integer_black}"
            );
            let expected_flags = if value == 0 {
                QualityFlags::NO_DATA
            } else if f64::from(value) >= saturation[channel(x, y)] {
                QualityFlags::SATURATED
            } else {
                QualityFlags::default()
            };
            assert_eq!(flags.at(y * 8 + x), expected_flags, "({x}, {y}): {value}");
        }
    }
    assert_eq!(flags.count(QualityFlags::NO_DATA), 1);
    assert_eq!(flags.at(0), QualityFlags::SATURATED);
    assert_eq!(flags.at(2), QualityFlags::default());
}

/// A pattern counted from an origin that is not the first visible photosite is read from there, a
/// 2 × 2 one folded into the channels and any other kept. On BGGR, its second green read as channel
/// 3, the cells 100, 200, 300, 400 lie in order on the first four photosites from (0, 0), and from
/// (1, 1) in reverse; a row of 0, 10, 20 from (1, 0) adds 10, 20, 0.
#[test]
fn a_pattern_starts_at_its_own_origin() {
    const BGGR: u32 = 0x3636_3636;
    let mut cblack = no_black();
    cblack[4] = 2;
    cblack[5] = 2;
    cblack[6..10].copy_from_slice(&[100, 200, 300, 400]);
    for (origin, expected) in [
        (USizeVec2::ZERO, [100.0, 200.0, 300.0, 400.0]),
        (USizeVec2::ONE, [400.0, 300.0, 200.0, 100.0]),
    ] {
        let folded = level(&LibrawBlack {
            maximum: 16_383,
            filters: BGGR,
            pattern_origin: origin,
            ..reported(&cblack)
        });
        let levels = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .map(|(x, y)| folded.at(raw::filter_color(BGGR, y, x), x, y));
        assert_eq!(levels, expected, "{origin}");
    }

    let mut cblack = no_black();
    cblack[4] = 1;
    cblack[5] = 3;
    cblack[6..9].copy_from_slice(&[0, 10, 20]);
    let row = level(&LibrawBlack {
        maximum: 16_383,
        pattern_origin: USizeVec2::new(1, 0),
        ..reported(&cblack)
    });
    assert_eq!([0, 1, 2].map(|x| row.at(0, x, 0)), [10.0, 20.0, 0.0]);
}

/// Where LibRaw truncated a mean of the masked pixels, the mean itself is used. Sums 204 837,
/// 204 900, 205 012, 204 899 over 100 pixels truncate to 2048, 2049, 2050, 2048, and `unpack`
/// moves the least, 2048, into `black`, leaving `cblack` 0, 1, 2, 0. The means are 2048.37, 2049,
/// 2050.12, 2048.99; the least, 2048.37, is the common level, and a channel is that plus its
/// difference from it, which rounds at f64's 2⁻⁴² of 2048, so 1e-9.
///
/// A `cblack` that is not those truncations keeps its integers, as does one beside a spatial
/// pattern, which a masked-area black never leaves. A DNG whose masked areas gave its black states
/// levels of 0, which those means replace.
#[test]
fn the_masked_mean_replaces_its_truncation() {
    let sums = [204_837, 204_900, 205_012, 204_899];
    let masked = [sums[0], sums[1], sums[2], sums[3], 100, 100, 100, 100];
    let mut cblack = no_black();
    cblack[..4].copy_from_slice(&[0, 1, 2, 0]);
    let floats: Box<[f32; 4104]> = vec![0.0; 4104].into_boxed_slice().try_into().unwrap();
    let with = |cblack: &[u32; 4104], dng| {
        BlackLevel::from_libraw(&LibrawBlack {
            black: 2048,
            cblack,
            maximum: 16_383,
            filters: RGGB,
            pattern_origin: USizeVec2::ZERO,
            dng,
            masked,
        })
        .unwrap()
    };
    let from = |cblack: &[u32; 4104]| with(cblack, None);
    let exact = from(&cblack);
    assert_eq!(exact.common, 2048.37);
    for (c, &sum) in sums.iter().enumerate() {
        let mean = f64::from(sum) / 100.0;
        assert!((exact.of_channel(c) - mean).abs() < 1e-9, "channel {c}");
    }
    let stated = DngLevels {
        black: 0.0,
        cblack: &floats,
    };
    assert_eq!(with(&cblack, Some(stated)).common, 2048.37);

    let mut elsewhere = cblack.clone();
    elsewhere[1] += 1;
    assert_eq!(from(&elsewhere).common, 2048.0);
    // A 1×1 pattern of 0 on the same channels: a pattern says the black came from no mask.
    let mut patterned = cblack;
    patterned[4] = 1;
    patterned[5] = 1;
    let patterned = from(&patterned);
    assert_eq!(patterned.common, 2048.0);
    assert_eq!(patterned.of_channel(2), 2050.0);
}

/// A DNG's float levels replace LibRaw's roundings of them when each is within one ADU: a
/// `BlackLevel` of 256.4 that LibRaw truncated to 256. Floats that differ from the integers by a
/// whole ADU or more did not give LibRaw's black, and the integers stand.
#[test]
fn a_dngs_float_levels_replace_their_roundings() {
    let cblack = no_black();
    let floats: Box<[f32; 4104]> = vec![0.0; 4104].into_boxed_slice().try_into().unwrap();
    let dng = |black: f32| {
        BlackLevel::from_libraw(&LibrawBlack {
            black: 256,
            cblack: &cblack,
            maximum: 4095,
            filters: RGGB,
            pattern_origin: USizeVec2::ZERO,
            dng: Some(DngLevels {
                black,
                cblack: &floats,
            }),
            masked: [0; 8],
        })
        .unwrap()
        .common
    };
    assert_eq!(dng(256.4), f64::from(256.4f32));
    assert_eq!(dng(257.5), 256.0);
}

/// A black that reaches `maximum` in any channel or cell is refused, not only a common level that
/// does (here the common level 100 is below 140, but red adds 50), and so is a spatial pattern
/// larger than LibRaw's table.
#[test]
fn file_values_that_leave_no_range_are_refused() {
    let error = BlackLevel::from_libraw(&LibrawBlack {
        black: 512,
        cblack: &no_black(),
        maximum: 512,
        filters: RGGB,
        pattern_origin: USizeVec2::ZERO,
        dng: None,
        masked: [0; 8],
    })
    .unwrap_err();
    assert!(matches!(
        error,
        BlackLevelError::BlackExceedsMaximum { maximum: 512, .. }
    ));

    let mut cblack = no_black();
    cblack[0] = 50;
    cblack[1] = 0;
    let error = BlackLevel::from_libraw(&LibrawBlack {
        black: 100,
        cblack: &cblack,
        maximum: 140,
        filters: RGGB,
        pattern_origin: USizeVec2::ZERO,
        dng: None,
        masked: [0; 8],
    })
    .unwrap_err();
    assert!(matches!(
        error,
        BlackLevelError::BlackExceedsMaximum { black, maximum: 140 } if black == 150.0
    ));

    let mut oversized = no_black();
    oversized[4] = 64;
    oversized[5] = 65;
    let error = BlackLevel::from_libraw(&LibrawBlack {
        black: 0,
        cblack: &oversized,
        maximum: 4096,
        filters: RGGB,
        pattern_origin: USizeVec2::ZERO,
        dng: None,
        masked: [0; 8],
    })
    .unwrap_err();
    assert!(matches!(
        error,
        BlackLevelError::SpatialPatternTooLarge {
            width: 65,
            height: 64,
            capacity: 4098
        }
    ));
}
