use common::{Buffer2, CancelToken};

use crate::image::cfa::cfa_color::CfaColor;
use crate::image::cfa::demosaic::mosaic_view::MosaicView;
use crate::image::cfa::demosaic::xtrans::markesteijn::{self, MarkesteijnPasses};
use crate::image::cfa::xtrans_pattern::XTransPattern;
use crate::image::error::XTransPatternError;
use crate::internals::assertions::assert_close;
use crate::internals::cfa::XTRANS_PATTERN;
use common::Rng;
use common::USize2;
use glam::USizeVec2;

#[test]
fn xtrans_pattern_color_at() {
    let pattern = XTRANS_PATTERN;
    assert_eq!(pattern.color_at(USizeVec2::new(0, 0)), CfaColor::Green);
    assert_eq!(pattern.color_at(USizeVec2::new(2, 0)), CfaColor::Red);
    assert_eq!(pattern.color_at(USizeVec2::new(5, 0)), CfaColor::Blue);
    assert_eq!(pattern.color_at(USizeVec2::new(0, 2)), CfaColor::Blue);
    assert_eq!(
        pattern.color_at(USizeVec2::new(0, 6)),
        pattern.color_at(USizeVec2::new(0, 0))
    );
    assert_eq!(
        pattern.color_at(USizeVec2::new(6, 0)),
        pattern.color_at(USizeVec2::new(0, 0))
    );
    assert_eq!(
        pattern.color_at(USizeVec2::new(12, 12)),
        pattern.color_at(USizeVec2::new(0, 0))
    );
}

#[test]
#[should_panic(expected = "not an X-Trans layout")]
fn a_new_pattern_panics_on_a_refused_layout() {
    XTransPattern::new([[1; 6]; 6]);
}

#[test]
fn xtrans_pattern_invalid_metadata() {
    let invalid_value_pattern = [
        [1, 0, 1, 1, 2, 1],
        [2, 1, 3, 0, 1, 0], // 3 is invalid
        [1, 2, 1, 1, 0, 1],
        [1, 2, 1, 1, 0, 1],
        [0, 1, 0, 2, 1, 2],
        [1, 0, 1, 1, 2, 1],
    ];
    let invalid_value = XTransPattern::checked(invalid_value_pattern).unwrap_err();
    assert_eq!(
        invalid_value,
        XTransPatternError::Value {
            row: 1,
            col: 2,
            value: 3,
        }
    );

    let mut pattern = XTRANS_PATTERN.rows();
    pattern[0][2] = 1;
    assert_eq!(
        XTransPattern::checked(pattern).unwrap_err(),
        XTransPatternError::ColorCounts { actual: [7, 21, 8] }
    );

    let invalid_geometry = XTransPattern::checked([
        [1, 0, 1, 1, 2, 1],
        [2, 1, 2, 0, 1, 0],
        [1, 2, 1, 1, 0, 1],
        [1, 2, 1, 1, 0, 1],
        [0, 1, 0, 2, 1, 2],
        [1, 0, 1, 1, 2, 1],
    ])
    .unwrap_err();
    assert_eq!(
        invalid_geometry,
        XTransPatternError::GreenNeighborhood {
            row: 1,
            col: 1,
            neighbors: [1, 0, 3],
        }
    );

    // Greens that do not repeat every three, so the hexagons leave entries unset: row 0 has a
    // green at column 4, where column 1 holds blue.
    assert_eq!(
        XTransPattern::checked([
            [0, 2, 1, 0, 1, 0],
            [1, 2, 1, 0, 2, 1],
            [1, 0, 1, 1, 1, 1],
            [2, 1, 2, 2, 0, 1],
            [1, 0, 1, 1, 0, 1],
            [1, 1, 1, 1, 2, 2],
        ])
        .unwrap_err(),
        XTransPatternError::GreenPeriod { row: 0, col: 4 }
    );

    // Greens every three rows and columns, every other check met, but every green has a green
    // neighbour: no solitary green.
    assert_eq!(
        XTransPattern::checked([
            [1, 1, 1, 1, 1, 1],
            [1, 0, 0, 1, 2, 2],
            [1, 0, 0, 1, 2, 2],
            [1, 1, 1, 1, 1, 1],
            [1, 2, 2, 1, 0, 0],
            [1, 2, 2, 1, 0, 0],
        ])
        .unwrap_err(),
        XTransPatternError::Hexagons
    );

    // Red and blue alternate by rows, so three columns on from the red at (0, 1) is a red again.
    let striped = [[1, 0, 1, 1, 0, 1], [2, 1, 2, 2, 1, 2], [1, 0, 1, 1, 0, 1]];
    let [first, second, third] = striped;
    assert_eq!(
        XTransPattern::checked([first, second, third, first, second, third]).unwrap_err(),
        XTransPatternError::ColorSwap { row: 0, col: 1 }
    );

    // Deserializing checks the layout too.
    let stored = common::SerdeFormat::Ron.serialize(&XTRANS_PATTERN).unwrap();
    let restored: XTransPattern = common::SerdeFormat::Ron.deserialize(&stored).unwrap();
    assert_eq!(restored, XTRANS_PATTERN);
    let mut corrupted = invalid_value_pattern;
    corrupted[1][2] = 3;
    let stored = common::SerdeFormat::Ron.serialize(&corrupted).unwrap();
    assert!(
        common::SerdeFormat::Ron
            .deserialize::<XTransPattern>(&stored)
            .is_err()
    );
}

/// The hexagons of the Fujifilm layout are dcraw's `allhex` for it, entry for entry, as
/// `(dy, dx)`, from an independent transcription of `xtrans_interpolate`'s loop. Its solitary
/// green is at row 2, column 2.
#[test]
fn the_hexagons_are_dcraws() {
    #[rustfmt::skip]
    let expected: [[[(i8, i8); 8]; 3]; 3] = [
        [
            [(0, -1), (0, 2), (-1, 0), (2, 0), (-1, -1), (2, 2), (-1, 1), (1, -1)],
            [(0, 1), (0, -2), (-1, 0), (2, 0), (1, 1), (-1, -1), (-1, 1), (2, -2)],
            [(0, 1), (0, -1), (2, 0), (-1, 0), (1, 1), (1, -1), (0, 0), (0, 0)],
        ],
        [
            [(0, -1), (0, 2), (1, 0), (-2, 0), (-1, -1), (1, 1), (1, -1), (-2, 2)],
            [(0, 1), (0, -2), (1, 0), (-2, 0), (1, 1), (-2, -2), (1, -1), (-1, 1)],
            [(0, -1), (0, 1), (-2, 0), (1, 0), (-1, -1), (-1, 1), (0, 0), (0, 0)],
        ],
        [
            [(-1, 0), (1, 0), (0, 2), (0, -1), (-1, 1), (1, 1), (0, 0), (0, 0)],
            [(1, 0), (-1, 0), (0, -2), (0, 1), (1, -1), (-1, -1), (0, 0), (0, 0)],
            [(0, -1), (0, 2), (1, 0), (-2, 0), (-1, -1), (1, 1), (1, -1), (-2, 2)],
        ],
    ];
    let hexagons = XTRANS_PATTERN.hexagons();
    for (row, cells) in expected.iter().enumerate() {
        for (col, cell) in cells.iter().enumerate() {
            let actual: Vec<(i8, i8)> = hexagons
                .at(USizeVec2::new(col + 6, row + 3))
                .iter()
                .map(|offset| (offset.dy, offset.dx))
                .collect();
            assert_eq!(actual, cell, "row {row}, column {col}");
        }
    }
    assert_eq!(hexagons.solitary(), USizeVec2::new(2, 2));
}

/// A uniform frame demosaics to itself at any level and either pass count, faint and signed
/// included: every candidate averages equal values, which round a few times, 2⁻²¹ of the level at
/// most. The frame is large enough for the tiles.
#[test]
fn a_uniform_frame_demosaics_to_itself() {
    let size = USize2::new(96, 96);
    for passes in [MarkesteijnPasses::One, MarkesteijnPasses::Three] {
        for level in [-1e-4f32, 0.0, 1e-5, 1e-4, 1e-2, 0.5] {
            let rgb = markesteijn::demosaic(
                &MosaicView::new(&Buffer2::new_filled(size, level), XTRANS_PATTERN),
                passes,
                &CancelToken::never(),
            )
            .unwrap();
            assert!(rgb.iter().all(|plane| plane.len() == size.pixel_count()));
            for &value in rgb.iter().flatten() {
                assert_close!(
                    value,
                    level,
                    level.abs() / (1 << 21) as f32,
                    "{passes:?} level {level}: {value}"
                );
            }
        }
    }
}

/// Markesteijn is odd: its color differences, gradients and homogeneity are odd or even in the
/// samples, and its green bounds swap under a negation, so the negated mosaic demosaics to the
/// negated output, bit for bit. The field lies below zero throughout, as a dark-subtracted
/// background can, in diagonal stripes whose edges make interpolated greens overshoot their
/// hexagon's bounds, so the clamp decides them; the frame is large enough for the tiles.
#[test]
fn markesteijn_is_odd() {
    let size = USize2::new(96, 96);
    let mut rng = Rng::seeded(13);
    let data = Buffer2::from_fn(size, |at| {
        let stripe = (at.x + at.y) % 7 < 3;
        (if stripe { -0.05 } else { -0.45 }) + 0.01 * (rng.unit_f32() - 0.5)
    });
    let negated = Buffer2::new(size, data.iter().map(|&value| -value).collect());
    for passes in [MarkesteijnPasses::One, MarkesteijnPasses::Three] {
        let demosaic = |data: &Buffer2<f32>| {
            markesteijn::demosaic(
                &MosaicView::new(data, XTRANS_PATTERN),
                passes,
                &CancelToken::never(),
            )
            .unwrap()
        };
        let planes = demosaic(&data);
        let mirrored = demosaic(&negated);
        for (channel, (plane, mirror)) in planes.iter().zip(&mirrored).enumerate() {
            for (idx, (&value, &negative)) in plane.iter().zip(mirror).enumerate() {
                assert_eq!(
                    (-value).to_bits(),
                    negative.to_bits(),
                    "{passes:?} channel {channel} at {idx}"
                );
            }
        }
    }
}

#[test]
fn f32_demosaic_preserves_signed_native_samples() {
    let size = USize2::new(96, 96);
    let pattern = XTRANS_PATTERN;
    let data = Buffer2::from_fn(size, |at| {
        ((at.y * size.width + at.x) % 17) as f32 * 0.25 - 2.0
    });
    let rgb = markesteijn::demosaic(
        &MosaicView::new(&data, pattern),
        MarkesteijnPasses::One,
        &CancelToken::never(),
    )
    .unwrap();
    for y in 0..size.height {
        for x in 0..size.width {
            let channel = pattern.color_at(USizeVec2::new(x, y)) as usize;
            let expected = data[y * size.width + x];
            let actual = rgb[channel][y * size.width + x];
            assert_close!(
                actual,
                expected,
                1e-6,
                "native channel {channel} at ({x}, {y}) changed from {expected} to {actual}"
            );
        }
    }
}

/// A uniform pedestal passes through, as every candidate is an affine combination of samples, to
/// rounding. The samples are random, as rounding ranks two candidates that tie exactly. A
/// high-contrast frame keeps its overshoot: the caller clamps the range.
#[test]
fn f32_demosaic_is_equivariant_to_a_uniform_pedestal() {
    let size = USize2::new(96, 96);
    let pedestal = 0.375;
    let mut rng = Rng::seeded(41);
    let base = Buffer2::from_fn(size, |_| 0.2 + 0.5 * rng.unit_f32());
    let shifted = Buffer2::new(size, base.iter().map(|value| value + pedestal).collect());
    for passes in [MarkesteijnPasses::One, MarkesteijnPasses::Three] {
        let run = |data: &Buffer2<f32>| {
            let view = MosaicView::new(data, XTRANS_PATTERN);
            markesteijn::demosaic(&view, passes, &CancelToken::never()).unwrap()
        };
        let base_rgb = run(&base);
        let shifted_rgb = run(&shifted);
        for (channel, (base_channel, shifted_channel)) in
            base_rgb.iter().zip(&shifted_rgb).enumerate()
        {
            for (pixel, (&base_value, &shifted_value)) in
                base_channel.iter().zip(shifted_channel).enumerate()
            {
                assert!(
                    (shifted_value - base_value - pedestal).abs() < 2e-6,
                    "{passes:?} channel {channel} pixel {pixel}: expected pedestal {pedestal}, \
                     got {}",
                    shifted_value - base_value
                );
            }
        }
    }

    let contrast = USize2::new(30, 30);
    let blocks = Buffer2::from_fn(contrast, |at| {
        if (at.x / 2 + at.y / 3) % 2 == 0 {
            0.008
        } else {
            0.977
        }
    });
    let rgb = markesteijn::demosaic(
        &MosaicView::new(&blocks, XTRANS_PATTERN),
        MarkesteijnPasses::One,
        &CancelToken::never(),
    )
    .unwrap();
    assert!(
        rgb.iter()
            .flatten()
            .any(|value| !(0.0..=1.0).contains(value)),
        "high-contrast interpolation should retain a legitimate overshoot"
    );
}
