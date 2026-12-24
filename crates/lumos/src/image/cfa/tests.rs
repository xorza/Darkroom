use common::Libm;
use std::f64::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

use arrayvec::ArrayVec;
use common::{Buffer2, CancelToken};

use crate::frame::frame_stats::FrameStats;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::*;
use crate::image::cfa::cfa_type::*;
use crate::image::cfa::demosaic::Demosaic;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::FlatGain;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::image_provenance::{ColorProvenance, DemosaicProvenance};
use crate::internals::cfa::{XTRANS_PATTERN, make_cfa};
use crate::internals::test_rng::TestRng;
use crate::io::raw;
use crate::math::pixel_gaussian::PixelGaussian;
use crate::noise::QUANTIZATION_SIGMA_PER_STEP;
use common::USize2;
use glam::USizeVec2;

#[test]
fn a_null_is_repaired_from_its_same_color_neighbours_before_demosaic() {
    // Mono, so the demosaic is a copy and the output is exactly what the repair put there. The
    // null holds an unrelated value (900) and all its neighbours read 0.5, so their median is 0.5.
    // Left alone, a mosaic demosaic would carry the 900 into every pixel its interpolation
    // reached, which no mask covers.
    let size = USize2::new(4usize, 4usize);
    let mut pixels = vec![0.5f32; size.pixel_count()];
    pixels[5] = 900.0;
    let mut nulls = vec![0.0f32; size.pixel_count()];
    nulls[5] = f32::NAN;
    let mut cfa = make_cfa(size, pixels, CfaType::Mono);
    cfa.set_flags(PixelFlags::of_non_finite(size, &[&nulls]));

    // A repaired null is flagged so, and a second repair leaves it, though a neighbour moved.
    let mut repaired = cfa.clone();
    repaired.repair_nulls();
    assert_eq!(repaired.data()[5], 0.5);
    assert_eq!(
        repaired.flags().unwrap().at(5),
        QualityFlags::NO_DATA.union(QualityFlags::REPAIRED)
    );
    repaired.data_mut()[4] = 0.25;
    repaired.repair_nulls();
    assert_eq!(repaired.data()[5], 0.5);
    repaired.data_mut()[5] = 0.75;
    repaired
        .metadata
        .derived
        .set_calibration(CalibrationState::FLAT);
    let calibrated = repaired.demosaic_measured(MarkesteijnPasses::One);
    assert_eq!(calibrated.channel(0).pixels()[5], 0.75);

    // A frame read back from FITS holds the decoder's fill under its null, not flagged repaired.
    let mut reloaded = cfa.clone();
    reloaded
        .metadata
        .derived
        .set_calibration(CalibrationState::FLAT);
    let reloaded = reloaded.demosaic_measured(MarkesteijnPasses::One);
    assert_eq!(reloaded.channel(0).pixels()[5], 0.5);

    let demosaiced = cfa.demosaic_measured(MarkesteijnPasses::One);
    assert_eq!(demosaiced.channel(0).pixels()[5], 0.5);
    // The mask stays at its own extent: this pixel was reconstructed, not measured.
    assert!(
        demosaiced
            .flags()
            .unwrap()
            .mask_of(QualityFlags::NO_DATA)
            .get(5)
    );
    assert_eq!(demosaiced.flags().unwrap().count(QualityFlags::NO_DATA), 1);
}

/// The demosaic measures each color's noise on the mosaic, before interpolation correlates
/// neighbours: the demosaiced frame's noise, sky and quantization σ are the mosaic's own, bit for
/// bit. Measured on the correlated pixels, every channel reads less than its color's σ. A 64 × 64
/// RGGB mosaic: red 0.125 ± 0.02, green 0.25 ± 0.01, blue 0.375 ± 0.03, with a step of 1/4096.
/// Divided by a flat, the frame keeps the flat's gain through the demosaic, and the noise split by
/// that gain is the mosaic's too.
#[test]
fn a_demosaiced_frame_keeps_its_mosaics_noise() {
    let size = USize2::new(64, 64);
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let (level, sigma) = ([0.125f32, 0.25, 0.375], [0.02f32, 0.01, 0.03]);
    let mut rng = TestRng::new(7);
    let pixels = (0..size.pixel_count())
        .map(|idx| {
            let color = cfa_type.slot_at(USizeVec2::new(idx % 64, idx / 64));
            level[color] + sigma[color] * rng.next_gaussian_f32()
        })
        .collect();
    let mut cfa = make_cfa(size, pixels, cfa_type);
    cfa.metadata
        .derived
        .set_quantization_sigma(Some(QUANTIZATION_SIGMA_PER_STEP / 4096.0));
    let gain = Arc::new(FlatGain::of_divisor(
        &Buffer2::from_fn((64, 64), |at| 1.0 - 0.5 * at.x as f32 / 64.0),
        &cfa_type,
        |_| false,
    ));
    let mut flattened = cfa.clone();
    flattened.set_flat_gain(Some(FrameGain::Shared(Arc::clone(&gain))));
    let flattened_mosaic = FrameStats::measure(&flattened);
    let flattened = flattened.demosaic_measured(MarkesteijnPasses::One);
    let Some(FrameGain::Shared(carried)) = flattened.flat_gain() else {
        panic!("the demosaic carries the shared gain");
    };
    assert!(Arc::ptr_eq(carried, &gain));
    let flattened_frame = FrameStats::measure(&flattened);
    assert_eq!(flattened_frame.bg, flattened_mosaic.bg);

    let mosaic = FrameStats::measure(&cfa);
    let mut demosaiced = cfa.demosaic_measured(MarkesteijnPasses::One);
    assert_eq!(demosaiced.metadata.derived.quantization_sigma(), None);
    let frame = FrameStats::measure(&demosaiced);
    assert_eq!(frame.bg, mosaic.bg);
    assert_eq!(frame.sky, mosaic.sky);
    assert_eq!(frame.quantization_sigma, mosaic.quantization_sigma);
    assert!(frame.bg.iter().all(|split| split.read_share == 0.0));

    demosaiced.metadata.derived.set_mosaic_noise(None);
    let correlated = FrameStats::measure(&demosaiced);
    for color in 0..3 {
        assert!(
            correlated.bg[color].variance < mosaic.bg[color].variance,
            "color {color}: {:?} against the mosaic's {:?}",
            correlated.bg[color],
            mosaic.bg[color]
        );
    }
}

#[test]
fn data_len() {
    let img = CfaImage::from_plane(
        Buffer2::new((10, 20), vec![0.0; 200]),
        CfaType::Mono,
        ImageMetadata::default(),
    );
    assert_eq!(img.data().len(), 200);
    assert_eq!(img.metadata.derived.quantization_sigma(), None);
}

#[test]
fn each_pattern_names_its_demosaic() {
    for (cfa_type, demosaic, color) in [
        (
            CfaType::Mono,
            DemosaicProvenance::None,
            ColorProvenance::Monochrome,
        ),
        (
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            DemosaicProvenance::LumosRcd,
            ColorProvenance::SensorRgb,
        ),
        (
            CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
            DemosaicProvenance::LumosMarkesteijn {
                passes: MarkesteijnPasses::Three,
            },
            ColorProvenance::SensorRgb,
        ),
    ] {
        assert_eq!(
            Demosaic::of(cfa_type, MarkesteijnPasses::Three).provenance(),
            demosaic,
            "{cfa_type:?}"
        );
        assert_eq!(cfa_type.planes_color(), color, "{cfa_type:?}");
    }
}

/// The color at every position of two periods, for each pattern, from each source that states it
/// (the `BAYERPAT` spelling, LibRaw's `filters` word, `BayerPattern`, `CfaType`); mono is
/// red-index 0 everywhere and X-Trans is its rows, both wrapping.
///
/// The photosites of each color, counted per phase, match a count of `color_at` over the frame. A
/// 5 × 3 RGGB has its reds at even columns of even rows, 3 × 2 = 6, its blues at odd of odd,
/// 2 × 1 = 2, and the greens the other 7; a 6 × 6 X-Trans period has 8 reds, 20 greens, 8 blues.
#[test]
fn every_pattern_names_the_color_at_each_position() {
    let color_of = |letter: u8| -> usize {
        match letter {
            b'R' => 0,
            b'G' => 1,
            b'B' => 2,
            _ => unreachable!(),
        }
    };
    for (pattern, filters) in [
        (BayerPattern::Rggb, 0x9494_9494),
        (BayerPattern::Bggr, 0x1616_1616),
        (BayerPattern::Grbg, 0x6161_6161),
        (BayerPattern::Gbrg, 0x4949_4949),
    ] {
        let spelling = pattern.bayerpat().as_bytes();
        for y in 0..4 {
            for x in 0..4 {
                let expected = color_of(spelling[(y % 2) * 2 + x % 2]);
                let pos = USizeVec2::new(x, y);
                assert_eq!(pattern.color_at(pos).idx(), expected, "{pattern:?} {pos:?}");
                assert_eq!(
                    CfaType::Mosaic(Mosaic::Bayer(pattern)).slot_at(pos),
                    expected
                );
                assert_eq!(raw::filter_color(filters, y, x), expected);
            }
        }
    }
    for y in 0..12 {
        for x in 0..12 {
            let pos = USizeVec2::new(x, y);
            assert_eq!(CfaType::Mono.slot_at(pos), 0);
            assert_eq!(
                CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)).slot_at(pos),
                usize::from(XTRANS_PATTERN.rows()[y % 6][x % 6])
            );
        }
    }

    let bayer = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let xtrans = CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN));
    assert_eq!(
        bayer.photosites_per_color(USize2::new(5, 3)).as_slice(),
        [6, 7, 2]
    );
    assert_eq!(
        xtrans.photosites_per_color(USize2::new(6, 6)).as_slice(),
        [8, 20, 8]
    );
    // An 8 × 8 Bayer frame at 10 samples a color steps by ⌊64 / 30⌋ = 2 periods, a 24 × 24
    // X-Trans one at 48 by ⌊576 / 144⌋ = 4: whole periods, so every row of the pattern is sampled.
    // A mono frame's period is a row, and its one color at 30 samples steps by ⌊64 / 30⌋ = 2.
    let rows = |cfa: CfaType, side: usize, per_color: usize| -> Vec<usize> {
        cfa.sampled_rows(USize2::new(side, side), per_color)
            .collect()
    };
    assert_eq!(rows(bayer, 8, 10), [0, 1, 4, 5]);
    assert_eq!(rows(xtrans, 24, 48), [0, 1, 2, 3, 4, 5]);
    assert_eq!(rows(CfaType::Mono, 8, 30), [0, 2, 4, 6]);
    assert_eq!(rows(bayer, 8, 64), (0..8).collect::<Vec<_>>());
    for cfa in [CfaType::Mono, bayer, xtrans] {
        for size in [USize2::new(1, 1), USize2::new(5, 3), USize2::new(7, 13)] {
            let mut counted = vec![0; cfa.color_count()];
            for y in 0..size.height {
                for x in 0..size.width {
                    counted[cfa.slot_at(USizeVec2::new(x, y))] += 1;
                }
            }
            assert_eq!(
                cfa.photosites_per_color(size).as_slice(),
                counted,
                "{cfa:?} {size:?}"
            );
        }
    }
}

/// No input photosite moves an output pixel farther away than `Demosaic::support`: an impulse of
/// 20 on random texture, at several phases of each pattern, changes no pixel past the support by
/// more than 2⁻¹⁶ of the impulse. A wider survey, 40 textures at 6 phases on 128² frames, reached
/// exactly 10 for RCD and 11 and 16 for Markesteijn's one and three passes, by any change at all
/// for Markesteijn; this sample reaches 9, 11 and 14.
#[test]
fn the_demosaic_support_bounds_every_impulse_response() {
    const SIDE: usize = 64;
    for (cfa_type, passes) in [
        (
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            MarkesteijnPasses::One,
        ),
        (
            CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
            MarkesteijnPasses::One,
        ),
        (
            CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
            MarkesteijnPasses::Three,
        ),
    ] {
        let size = USize2::new(SIDE, SIDE);
        let mut reach = 0usize;
        for seed in 1..=6u64 {
            let mut rng = TestRng::new(seed);
            let base: Vec<f32> = (0..size.pixel_count())
                .map(|_| 0.2 + 0.3 * rng.next_f32())
                .collect();
            let reference = make_cfa(size, base.clone(), cfa_type).demosaic_measured(passes);
            for (cx, cy) in [(30usize, 30usize), (31, 30), (31, 31), (33, 32)] {
                let mut pixels = base.clone();
                pixels[cy * SIDE + cx] = 20.0;
                let threshold = (20.0 - base[cy * SIDE + cx]) / 65_536.0;
                let hit = make_cfa(size, pixels, cfa_type).demosaic_measured(passes);
                for channel in 0..3 {
                    for y in 0..SIDE {
                        for x in 0..SIDE {
                            let moved = (hit.channel(channel)[(x, y)]
                                - reference.channel(channel)[(x, y)])
                                .abs();
                            if moved > threshold {
                                reach = reach.max(x.abs_diff(cx).max(y.abs_diff(cy)));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            reach <= Demosaic::of(cfa_type, passes).support(),
            "{cfa_type:?}, {passes:?}: {reach}"
        );
    }
}

/// A bound on one photosite covers every output pixel it moves by a share of the noise, and a
/// repaired photosite stays where it was: a saturated photosite at (20, 20) flags the 11 × 11 square
/// around it, while the null at (40, 40), the defect at (40, 5) and the hit at (5, 40) flag their
/// own pixel alone, each `REPAIRED`. A bound a repair replaced spreads nowhere: the defects at
/// (5, 5), once saturated, and at (30, 5), once at the flat's floor, flag their own pixel alone.
#[test]
fn demosaic_spreads_flags_by_their_reach() {
    let size = USize2::new(48usize, 48usize);
    let mut cfa = make_cfa(
        size,
        vec![0.25; size.pixel_count()],
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    );
    cfa.set_flags(PixelFlags::from_fn(size, |idx| match idx {
        idx if idx == 20 * 48 + 20 => QualityFlags::SATURATED,
        idx if idx == 40 * 48 + 40 => QualityFlags::NO_DATA,
        idx if idx == 5 * 48 + 40 => QualityFlags::DEFECT.union(QualityFlags::REPAIRED),
        idx if idx == 40 * 48 + 5 => QualityFlags::COSMIC_RAY.union(QualityFlags::REPAIRED),
        idx if idx == 5 * 48 + 5 => QualityFlags::SATURATED,
        idx if idx == 5 * 48 + 30 => QualityFlags::FLAT_FLOOR,
        _ => QualityFlags::default(),
    }));
    cfa.mark_repaired(QualityFlags::DEFECT, &[5 * 48 + 5, 5 * 48 + 30]);
    let flags = cfa
        .demosaic_measured(MarkesteijnPasses::One)
        .flags()
        .cloned()
        .unwrap();
    assert_eq!(flags.count(QualityFlags::SATURATED), 11 * 11);
    assert_eq!(flags.count(QualityFlags::NO_DATA), 1);
    assert_eq!(flags.count(QualityFlags::FLAT_FLOOR), 0);
    assert_eq!(flags.count(QualityFlags::DEFECT), 3);
    assert_eq!(flags.count(QualityFlags::COSMIC_RAY), 1);
    assert_eq!(flags.count(QualityFlags::REPAIRED), 5);
    assert_eq!(
        flags.at_pos(USizeVec2::new(40, 5)),
        QualityFlags::DEFECT.union(QualityFlags::REPAIRED)
    );
    assert!(
        flags
            .at_pos(USizeVec2::new(15, 25))
            .intersects(QualityFlags::SATURATED)
    );
    assert!(
        !flags
            .at_pos(USizeVec2::new(26, 20))
            .intersects(QualityFlags::SATURATED)
    );
}

/// A star that clips moves nothing past [`DemosaicProvenance::bound_reach`] of a clipped photosite: against
/// the same noisy field unclipped, the pixels at each of the next 8 distances differ by under 0.1σ
/// of their own noise, rms, where those 2 px off differ by over 0.5σ. Stars of FWHM 2.5 px and of up
/// to 4 times the full well, 50 000 electrons, over a read noise of 3.
#[test]
fn a_clipped_star_moves_nothing_past_the_bounds_reach() {
    const PITCH: usize = 48;
    const PER_SIDE: usize = 8;
    const FULL_WELL: f64 = 50_000.0;
    let size = USize2::new(PITCH * PER_SIDE, PITCH * PER_SIDE);
    let gaussian = PixelGaussian {
        sigma: 2.5 / 2.354_82,
    };
    for (cfa_type, passes) in [
        (
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            MarkesteijnPasses::One,
        ),
        (
            CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
            MarkesteijnPasses::One,
        ),
        (
            CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
            MarkesteijnPasses::Three,
        ),
    ] {
        let mut rng = TestRng::new(21);
        let mut light = vec![0.01f64; size.pixel_count()];
        for star in 0..PER_SIDE * PER_SIDE {
            let corner = USizeVec2::new(star % PER_SIDE, star / PER_SIDE) * PITCH;
            let mut place = || 21.0 + 6.0 * f64::from(rng.next_f32());
            let centre = [place(), place()];
            let peak = 1.3 + 2.7 * f64::from(rng.next_f32());
            for y in 0..PITCH {
                for x in 0..PITCH {
                    light[(corner.y + y) * size.width + corner.x + x] += peak
                        * gaussian.mean_at(x as f64 - centre[0])
                        * gaussian.mean_at(y as f64 - centre[1]);
                }
            }
        }
        let sigma = |idx: usize| ((light[idx] * FULL_WELL + 9.0).sqrt() / FULL_WELL) as f32;
        let whole: Vec<f32> = (0..light.len())
            .map(|idx| light[idx] as f32 + sigma(idx) * rng.next_gaussian_f32())
            .collect();
        let clipped: Vec<f32> = whole.iter().map(|sample| sample.min(1.0)).collect();
        // Flagged alike, so both take their balance and noise from the same photosites.
        let [whole, clipped] = [&whole, &clipped].map(|samples| {
            let mut cfa = make_cfa(size, samples.clone(), cfa_type);
            cfa.set_flags(PixelFlags::from_fn(size, |idx| {
                if whole[idx] > 1.0 {
                    QualityFlags::SATURATED
                } else {
                    QualityFlags::default()
                }
            }));
            cfa.demosaic_measured(passes)
        });
        let reach = Demosaic::of(cfa_type, passes).provenance().bound_reach();
        let mut at = PixelFlags::from_fn(size, |idx| {
            if light[idx] > 1.0 {
                QualityFlags::SATURATED
            } else {
                QualityFlags::default()
            }
        })
        .unwrap();
        for distance in 1..=reach + 8 {
            let inner = at.clone();
            at.dilate(1, QualityFlags::default());
            let (mut sum, mut count) = (0.0f64, 0usize);
            for idx in 0..light.len() {
                if !inner.is_flagged(idx) && at.is_flagged(idx) {
                    for channel in 0..3 {
                        let moved = (clipped.channel(channel)[idx] - whole.channel(channel)[idx])
                            / sigma(idx);
                        sum += f64::from(moved * moved);
                        count += 1;
                    }
                }
            }
            let rms = (sum / count as f64).sqrt();
            let context = format!("{cfa_type:?} {passes:?}, {distance} px off: {rms}σ");
            if distance == 2 {
                assert!(rms > 0.5, "{context}");
            }
            if distance > reach {
                assert!(rms < 0.1, "{context}");
            }
        }
    }
}

/// On a sky at zero RCD's green carries 0.87σ of the photosites' noise at the most, with no pixel
/// past 6.5σ, as its ratios divide by levels clear of zero; 1.03σ and 13.8σ without the pedestal.
/// Red and blue respond by half, so the camera's gains of 2 make their noise the largest. On a sky
/// of 5σ in balanced units nothing is raised, and the output is the kernel's own at those gains.
#[test]
fn rcd_adds_no_noise_to_a_sky_at_zero() {
    const SIGMA: f32 = 1e-3;
    let size = USize2::new(1024, 1024);
    let pattern = BayerPattern::Rggb;
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(pattern));
    let gains = [2.0f32, 1.0, 2.0];
    let mut rng = TestRng::new(22);
    let noise: Vec<f32> = (0..size.pixel_count())
        .map(|_| SIGMA * rng.next_gaussian_f32())
        .collect();
    let sky_at = |balanced: f32| {
        let samples = noise
            .iter()
            .enumerate()
            .map(|(idx, noise)| balanced / gains[cfa_type.slot_at(size.point_of(idx))] + noise)
            .collect();
        let mut cfa = make_cfa(size, samples, cfa_type);
        cfa.metadata.header.camera_white_balance = Some([2.0, 1.0, 2.0, 1.0]);
        cfa
    };

    let image = sky_at(0.0).demosaic_measured(MarkesteijnPasses::One);
    let green = image.channel(1).pixels();
    let variance = green
        .iter()
        .map(|&v| f64::from(v) * f64::from(v))
        .sum::<f64>()
        / green.len() as f64;
    let most = green.iter().fold(0.0f32, |most, v| most.max(v.abs()));
    assert!(variance.sqrt() < 0.87 * f64::from(SIGMA));
    assert!(most < 6.5 * SIGMA, "{most}");

    let bright = sky_at(10.0 * SIGMA);
    let kernel = Demosaic::Rcd(pattern)
        .run(bright.data().clone(), gains, None, &CancelToken::never())
        .unwrap();
    let image = bright.demosaic_measured(MarkesteijnPasses::One);
    for channel in 0..3 {
        assert_eq!(image.channel(channel), kernel.channel(channel), "{channel}");
    }
}

/// Neutral detail through a sensor whose channels respond with gains 1/2, 1 and 1/1.5 keeps less
/// false color when the camera balance is applied before the demosaic, as direction decisions
/// compare neighbours of different colors. Balanced back up, red and blue should equal green;
/// their RMS difference over the interior is 0.0013 against 0.0156 for RCD on a star of σ 1.3 px
/// and 0.0008 against 0.0032 on a soft edge, and 0.0045 against 0.023 and 0.0008 against 0.0094
/// for Markesteijn. The test asks for a third of the unbalanced error at most, below the least
/// ratio measured, 4.2.
#[test]
fn a_balanced_demosaic_keeps_neutral_detail_neutral() {
    let size = USize2::new(48, 48);
    let gains = [2.0f32, 1.0, 1.5];
    let star = |x: usize, y: usize| {
        let (dx, dy) = (x as f32 - 23.6, y as f32 - 24.3);
        0.1 + 0.8 * (-(dx * dx + dy * dy) / (2.0 * 1.3 * 1.3)).libm_exp()
    };
    let soft_edge =
        |x: usize, y: usize| 0.5 + 0.3 * ((x as f32 + 0.37 * y as f32 - 30.0) / 1.5).libm_tanh();
    let scenes: [&dyn Fn(usize, usize) -> f32; 2] = [&star, &soft_edge];
    for cfa_type in [
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
    ] {
        for (scene_idx, scene) in scenes.iter().enumerate() {
            let samples: Vec<f32> = (0..size.pixel_count())
                .map(|idx| {
                    let (x, y) = (idx % size.width, idx / size.width);
                    scene(x, y) / gains[cfa_type.slot_at(USizeVec2::new(x, y))]
                })
                .collect();
            let false_color = |balance: Option<[f32; 4]>| {
                let mut cfa = make_cfa(size, samples.clone(), cfa_type);
                cfa.metadata.header.camera_white_balance = balance;
                let image = cfa.demosaic_measured(MarkesteijnPasses::One);
                let (mut sum, mut count) = (0.0f64, 0);
                for y in 12..36 {
                    for x in 12..36 {
                        let green = image.channel(1)[(x, y)];
                        for (channel, gain) in [(0, gains[0]), (2, gains[2])] {
                            let error = image.channel(channel)[(x, y)] * gain - green;
                            sum += f64::from(error * error);
                            count += 1;
                        }
                    }
                }
                (sum / f64::from(count)).sqrt()
            };
            let balanced = false_color(Some([2.0, 1.0, 1.5, 1.0]));
            let unbalanced = false_color(None);
            assert!(
                balanced * 3.0 < unbalanced,
                "{cfa_type:?} scene {scene_idx}: balanced {balanced}, unbalanced {unbalanced}"
            );
        }
    }
}

/// The green proxy keeps every green photosite and fills the others from the greens of their 3×3
/// neighbourhood, weighed 1 beside and 1/√2 on a diagonal, over the mosaic `v = x + 10y`.
///
/// RGGB: red (0, 0) has greens (1, 0) and (0, 1) beside it, 1 and 10, so 5.5; blue (1, 1) has
/// greens 10, 12, 1 and 21 beside it, so 11, as a Bayer site's diagonals are never green.
/// X-Trans: red (2, 0) has greens (1, 0) and (3, 0) beside it, 1 and 3, and (1, 1) and (3, 1) on
/// its diagonals, 11 and 13, so `(4 + 24r) / (2 + 2r)` with `r = 1/√2`. A filled photosite carries
/// the flags of the greens it was filled from: green (1, 0) is saturated, and so are the red
/// (0, 0) and blue (1, 1) it fills, while blue (3, 3), whose greens are (2, 3), (4, 3), (3, 2)
/// and (3, 4), carries nothing: the defect repaired at green (3, 2) stays on it. The null at
/// green (2, 5), which no repair filled, reaches red (2, 4) beside it.
#[test]
fn the_green_proxy_fills_each_photosite_from_its_greens() {
    let size = USize2::new(6, 6);
    let pixels: Vec<f32> = (0..size.pixel_count())
        .map(|idx| (idx % 6 + 10 * (idx / 6)) as f32)
        .collect();
    let mut bayer = make_cfa(
        size,
        pixels.clone(),
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    );
    bayer.add_flags_where(QualityFlags::SATURATED, |idx| idx == 1);
    let repaired = QualityFlags::DEFECT.union(QualityFlags::REPAIRED);
    bayer.add_flags_where(repaired, |idx| idx == 15);
    bayer.add_flags_where(QualityFlags::NO_DATA, |idx| idx == 32);
    let proxy = bayer.green_proxy();
    let plane = proxy.channel(0);
    assert_eq!(plane[(0, 0)], 5.5);
    assert_eq!(plane[(1, 1)], 11.0);
    assert_eq!(plane[(1, 0)], 1.0, "a green photosite is kept");
    let flags = proxy.flags().unwrap();
    for (pixel, expected) in [
        (1, QualityFlags::SATURATED),
        (0, QualityFlags::SATURATED),
        (7, QualityFlags::SATURATED),
        (21, QualityFlags::default()),
        (15, repaired),
        (26, QualityFlags::NO_DATA),
        (32, QualityFlags::NO_DATA),
    ] {
        assert_eq!(flags.at(pixel), expected, "pixel {pixel}");
    }
    assert_eq!(
        proxy.metadata.derived.provenance().map(|p| p.demosaic),
        bayer
            .metadata
            .derived
            .provenance()
            .map(|_| DemosaicProvenance::GreenProxy)
    );

    let xtrans = make_cfa(
        size,
        pixels.clone(),
        CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
    )
    .green_proxy();
    let r = FRAC_1_SQRT_2;
    let expected = ((4.0 + 24.0 * r) / (2.0 + 2.0 * r)) as f32;
    let actual = xtrans.channel(0)[(2, 0)];
    assert!(
        (actual - expected).abs() <= f32::EPSILON * expected,
        "{actual}, expected {expected}"
    );

    // A filled mosaic mixes its samples, so its quantization step goes; a mono frame is its own
    // proxy.
    let quantized = |cfa_type| {
        let mut frame = make_cfa(size, pixels.clone(), cfa_type);
        frame.metadata.derived.set_quantization_sigma(Some(0.25));
        frame
    };
    let bayer = quantized(CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb))).green_proxy();
    assert_eq!(bayer.metadata.derived.quantization_sigma(), None);
    let mono = quantized(CfaType::Mono);
    let proxy = mono.green_proxy();
    assert_eq!(proxy.channel(0).pixels(), mono.data().pixels());
    assert_eq!(proxy.metadata.derived.quantization_sigma(), Some(0.25));
    assert_eq!(
        proxy.metadata.derived.provenance().map(|p| p.demosaic),
        mono.metadata.derived.provenance().map(|p| p.demosaic)
    );
}

/// A 2×1 frame holds 8 bytes of samples, 2 of flags, and the 8 bytes of a one-grid gain of its
/// own: 18. A gain it shares is its owner's to count: 10.
#[test]
fn ram_bytes_counts_the_plane_the_flags_and_an_own_gain() {
    let size = USize2::new(2, 1);
    let mut image = make_cfa(size, vec![0.1, 0.2], CfaType::Mono);
    assert_eq!(image.ram_bytes(), 8);
    image.set_flags(PixelFlags::from_fn(size, |idx| {
        QualityFlags::from_byte(u8::from(idx == 0))
    }));
    assert_eq!(image.ram_bytes(), 10);
    let gain = FlatGain::from_nodes(
        size,
        [Buffer2::new((2, 1), vec![1.5, 2.0])]
            .into_iter()
            .collect::<ArrayVec<_, 3>>(),
    );
    image.set_flat_gain(Some(FrameGain::Own(Box::new(gain.clone()))));
    assert_eq!(image.ram_bytes(), 18);
    image.set_flat_gain(Some(FrameGain::Shared(Arc::new(gain))));
    assert_eq!(image.ram_bytes(), 10);
}

/// Of a Bayer cell of 4, red and blue hold one photosite and green two, whichever corner red has;
/// of an X-Trans period of 36, 8, 20 and 8.
#[test]
fn photosite_shares_count_the_pattern() {
    for pattern in [BayerPattern::Rggb, BayerPattern::Gbrg] {
        assert_eq!(Mosaic::Bayer(pattern).photosite_shares(), [0.25, 0.5, 0.25]);
    }
    assert_eq!(
        Mosaic::XTrans(XTRANS_PATTERN).photosite_shares(),
        [8.0 / 36.0, 20.0 / 36.0, 8.0 / 36.0]
    );
}
