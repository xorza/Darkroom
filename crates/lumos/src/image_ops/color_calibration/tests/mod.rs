#[cfg(feature = "real-data")]
mod real_data;

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image_ops::color_calibration::color_balance::ColorBalance;
use crate::image_ops::color_calibration::neutralize_bg::*;
use crate::image_ops::color_calibration::scnr::*;
use crate::image_ops::error::OpError;
use crate::internals::assertions::{assert_close, assert_close_slice};
use crate::internals::images::{mono_image, rgb_image};
use crate::internals::test_rng::TestRng;
use common::{Libm, USize2};

/// Gains of (2, 1, 1.5) are kept as (1, 0.5, 0.75), over their greatest, so (0.1, 0.2, 0.2) comes
/// out (0.1, 0.1, 0.15). The camera's balance does the same through the header, its first green
/// taken, and a header that states none is refused with the image as it was. A balanced image states
/// a balance of 1, and taking it again changes nothing.
#[test]
fn a_color_balance_scales_by_its_gains_over_their_greatest() {
    let gains = ColorBalance::Gains {
        red: 2.0,
        green: 1.0,
        blue: 1.5,
    };
    for (balance, stated) in [
        (gains, None),
        (gains, Some([3.0, 1.0, 1.0, 1.0])),
        (ColorBalance::Camera, Some([2.0, 1.0, 1.5, 7.0])),
    ] {
        let mut image = rgb_image(USize2::new(1, 1), [vec![0.1], vec![0.2], vec![0.2]]);
        image.metadata.header.camera_white_balance = stated;
        balance.apply(&mut image).unwrap();
        let balanced = [0, 1, 2].map(|channel| image.channel(channel).pixels()[0]);
        assert_eq!(balanced, [0.1, 0.1, 0.2 * 0.75], "{balance:?}");
        assert_eq!(image.metadata.header.camera_white_balance, Some([1.0; 4]));
        ColorBalance::Camera.apply(&mut image).unwrap();
        let again = [0, 1, 2].map(|channel| image.channel(channel).pixels()[0]);
        assert_eq!(again, balanced);
    }

    let mut image = rgb_image(USize2::new(1, 1), [vec![0.1], vec![0.2], vec![0.2]]);
    assert!(matches!(
        ColorBalance::Camera.apply(&mut image),
        Err(OpError::NoCameraBalance)
    ));
    assert_eq!(image.channel(1).pixels(), &[0.2]);
    assert_eq!(image.metadata.header.camera_white_balance, None);
}

/// A green background at 0.3 over red and blue at 0.1, and a white star 0.4 above every channel.
/// The flat backgrounds are their own medians, exactly; neutralizing moves green down by 0.2 to the
/// darkest, which leaves every pixel neutral and the star 0.4 above it. Red and blue do not move;
/// green rounds twice — the shift, half an ulp of 0.2, and the sum, half an ulp of at most 0.7 —
/// so it meets red to under ε.
#[test]
fn neutralize_equalizes_backgrounds_and_makes_image_neutral() {
    let r = [vec![0.1; 7], vec![0.5, 0.5]].concat();
    let g = [vec![0.3; 7], vec![0.7, 0.7]].concat();
    let b = [vec![0.1; 7], vec![0.5, 0.5]].concat();
    let mut img = rgb_image(USize2::new(3, 3), [r.clone(), g, b.clone()]);

    let before = channel_bgs(&img).unwrap();
    assert_eq!((before.r, before.g, before.b), (0.1, 0.3, 0.1));

    NeutralizeBg.apply(&mut img).unwrap();

    assert_eq!(img.channel(0).pixels(), r.as_slice(), "red stays");
    assert_eq!(img.channel(2).pixels(), b.as_slice(), "blue stays");
    assert_close_slice!(img.channel(1).pixels(), r, f32::EPSILON, "green meets red");

    // Eight fills of 0 ahead of the same pixels outnumber them, and would be the median; flagged
    // `NO_DATA`, they are left out and the backgrounds read as before.
    let filled = |plane: &[f32]| [&[0.0; 8], plane].concat();
    let size = USize2::new(17, 1);
    let mut img = rgb_image(
        size,
        [filled(&r), filled(img.channel(1).pixels()), filled(&b)],
    );
    img.set_flags(PixelFlags::at_idxs(
        size,
        QualityFlags::NO_DATA,
        &(0..8).collect::<Vec<_>>(),
    ));
    let bg = channel_bgs(&img).unwrap();
    assert_eq!((bg.r, bg.b), (0.1, 0.1));
}

/// A nebula over the middle of the frame, 10σ in red, 1σ in green and 2σ in blue with a radius of
/// 0.15 of the width, leaves the sky beside it neutral: the channels start at one level and are
/// shifted by the same amount within 0.15σ. Read off the whole frame, red goes 0.68σ too low
/// against green. Under noise alone they keep within 0.05σ.
#[test]
fn a_nebula_leaves_the_sky_its_color() {
    const SIGMA: f32 = 0.001;
    let size = USize2::new(900, 600);
    let mut rng = TestRng::new(5);
    for (peaks, bound) in [([10.0f64, 1.0, 2.0], 0.15), ([0.0; 3], 0.05)] {
        let planes = peaks.map(|peak| {
            (0..size.pixel_count())
                .map(|idx| {
                    let dx = (idx % size.width) as f64 - 450.0;
                    let dy = (idx / size.width) as f64 - 300.0;
                    let nebula = peak * (-(dx * dx + dy * dy) / (2.0 * 135.0 * 135.0)).libm_exp();
                    0.05 + SIGMA * (nebula as f32 + rng.next_gaussian_f32())
                })
                .collect::<Vec<f32>>()
        });
        let bg = channel_bgs(&rgb_image(size, planes)).unwrap();
        for (name, channel) in [("red", bg.r), ("blue", bg.b)] {
            let off = (channel - bg.g).abs() / SIGMA;
            assert!(off <= bound, "peaks {peaks:?}: {name} is {off}σ off green");
        }
    }
}

/// `scnr` without the lightness given back, so green's cut shows alone.
const fn cut_alone(scnr: Scnr) -> Scnr {
    Scnr {
        preserve_lightness: false,
        ..scnr
    }
}

/// A cut pixel keeps its luma, `0.2126 R + 0.7152 G + 0.0722 B`. (0.3, 0.5, 0.3) is 0.44304 and
/// neutral at 0.3 once cut, so each channel comes out 0.44304. (0.9, 1, 0.1) is 0.91376, cut to
/// (0.9, 0.5, 0.1) of 0.55616: scaled by 1.643 red would pass white at 1.4787, so red holds at 1 and
/// the others at 0.5/0.9 and 0.1/0.9 of it. A pixel with no excess green keeps its bits, one past
/// white among them, and one cut to black stays black.
#[test]
fn scnr_keeps_the_lightness_of_what_it_cuts() {
    let mut img = rgb_image(
        USize2::new(5, 1),
        [
            vec![0.3, 0.9, 0.5, 1.5, 0.0],
            vec![0.5, 1.0, 0.3, 0.2, 0.4],
            vec![0.3, 0.1, 0.5, 1.5, 0.0],
        ],
    );
    Scnr::default().apply(&mut img).unwrap();
    let at = |idx: usize| [0, 1, 2].map(|channel| img.channel(channel).pixels()[idx]);
    for (idx, expected) in [
        (0usize, [0.443_04, 0.443_04, 0.443_04]),
        (1, [1.0, 0.5 / 0.9, 0.1 / 0.9]),
    ] {
        for (got, expected) in at(idx).into_iter().zip(expected) {
            assert_close!(got, expected, 4.0 * f32::EPSILON, "pixel {idx}");
        }
    }
    assert_eq!(at(2), [0.5, 0.3, 0.5]);
    assert_eq!(at(3), [1.5, 0.2, 1.5]);
    assert_eq!(at(4), [0.0; 3]);
}

/// Average-neutral clamps green to the red/blue mean and nothing else: (0.2, 0.6, 0.2) takes the
/// mean 0.2, exact; (0.5, 0.3, 0.5) is below its mean and stays.
#[test]
fn scnr_average_neutral_clamps_only_green_excess() {
    let mut img = rgb_image(
        USize2::new(2, 1),
        [vec![0.2, 0.5], vec![0.6, 0.3], vec![0.2, 0.5]],
    );
    cut_alone(Scnr::default()).apply(&mut img).unwrap();
    assert_eq!(img.channel(0).pixels(), &[0.2, 0.5], "R unchanged");
    assert_eq!(img.channel(1).pixels(), &[0.2, 0.3]);
    assert_eq!(img.channel(2).pixels(), &[0.2, 0.5], "B unchanged");
}

/// Additive mask, `G′ = G·(1 − amount)·(1 − m) + m·G` with `m = min(1, R + B)`, by hand. On
/// (0.2, 0.6, 0.2), `m = 0.4`: amount 0 keeps 0.6, ½ gives 0.6·½·0.6 + 0.4·0.6 = 0.42, and 1 gives
/// 0.24. Where `R + B` reaches 1 the mask saturates: `m = 1` keeps green whatever the amount,
/// exactly, as `1 − m` is 0. Otherwise six roundings of terms no larger than G, half an ulp each:
/// 3ε·G. Red and blue never move.
#[test]
fn scnr_additive_mask_hand_computed() {
    for ((r, g, b), amount, expected) in [
        ((0.2f32, 0.6f32, 0.2f32), 0.0f32, 0.6f64),
        ((0.2, 0.6, 0.2), 0.5, 0.42),
        ((0.2, 0.6, 0.2), 1.0, 0.24),
        ((0.7, 0.6, 0.5), 0.5, 0.6),
        ((0.7, 0.6, 0.5), 1.0, 0.6),
    ] {
        let mut img = rgb_image(USize2::new(1, 1), [vec![r], vec![g], vec![b]]);
        cut_alone(Scnr {
            protection: ScnrProtection::AdditiveMask,
            strength: amount,
            ..Scnr::default()
        })
        .apply(&mut img)
        .unwrap();
        let green = img.channel(1).pixels()[0];
        assert_close!(
            green,
            expected,
            3.0 * f32::EPSILON * g,
            "{r} {g} {b} at {amount}"
        );
        assert_eq!(
            (img.channel(0).pixels()[0], img.channel(2).pixels()[0]),
            (r, b)
        );
        if r + b >= 1.0 {
            assert_eq!(green, g, "saturated mask at {amount}");
        }
    }
}

/// Every protection at its full strength and halfway, by hand, each blending
/// `G′ = (1 − amount)·G + amount·G_full`. On (0.1, 0.6, 0.3): Average Neutral clamps to the mean 0.2,
/// Maximum Neutral to the larger 0.3; Additive Mask keeps `min(1, 0.4) = 0.4` of green, 0.24, and
/// Maximum Mask `max(0.1, 0.3) = 0.3` of it, 0.18. Halfway is the midpoint of 0.6 and each: 0.4,
/// 0.45, 0.42 and 0.39. Amount 0 changes nothing. Each value takes three roundings of terms no
/// larger than G: 2ε·G. Red and blue never move.
#[test]
fn every_protection_blends_by_its_amount() {
    let (r, g, b) = (0.1f32, 0.6f32, 0.3f32);
    for (protection, full, half) in [
        (ScnrProtection::AverageNeutral, 0.2, 0.4),
        (ScnrProtection::MaximumNeutral, 0.3, 0.45),
        (ScnrProtection::AdditiveMask, 0.24, 0.42),
        (ScnrProtection::MaximumMask, 0.18, 0.39),
    ] {
        let scnr = |strength| Scnr {
            protection,
            strength,
            ..Scnr::default()
        };
        for (amount, expected) in [(0.0f32, 0.6f64), (0.5, half), (1.0, full)] {
            let mut img = rgb_image(USize2::new(1, 1), [vec![r], vec![g], vec![b]]);
            cut_alone(scnr(amount)).apply(&mut img).unwrap();
            assert_close!(
                img.channel(1).pixels()[0],
                expected,
                2.0 * f32::EPSILON * g,
                "{protection:?} at {amount}"
            );
            assert_eq!(
                (img.channel(0).pixels()[0], img.channel(2).pixels()[0]),
                (r, b)
            );
        }
        let mut img = rgb_image(USize2::new(1, 1), [vec![r], vec![g], vec![b]]);
        assert!(scnr(1.5).apply(&mut img).is_err(), "{protection:?}");
    }
}

#[test]
fn color_ops_are_noops_on_mono() {
    let mut g = mono_image(USize2::new(2, 1), vec![0.3, 0.7]);
    ColorBalance::Camera.apply(&mut g).unwrap();
    NeutralizeBg.apply(&mut g).unwrap();
    Scnr::default().apply(&mut g).unwrap();
    assert_eq!(g.channel(0).pixels(), vec![0.3, 0.7], "mono left unchanged");
}
