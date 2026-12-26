use std::sync::Arc;

use common::Buffer2;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::frame::frame_stats::{FrameStats, SlotSamples, bands};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::FlatGain;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::internals::cfa::make_cfa;
use crate::math::statistics;
use crate::noise::ccd_noise::CcdNoise;
use common::Rng;
use common::USize2;
use glam::USizeVec2;

const SEED: u64 = 7;

/// An RGGB mosaic of constant colors, red 1/8, green 1/4, blue 3/8: each color's sky and median
/// is its own level, where the whole-mosaic median, 1/4, would put red's 1/8 below its sky and
/// blue's 3/8 above it, and a constant color has MAD 0. The noise model takes the quantization σ
/// 1/16 where the measured noise is 0, and the electrons per unit from 2 e⁻/ADU over a declared
/// 1000 ADU: 2000.
#[test]
fn a_mosaic_has_a_sky_per_color() {
    let size = USize2::new(8, 8);
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let pixels = (0..size.pixel_count())
        .map(|idx| match cfa.slot_at(USizeVec2::new(idx % 8, idx / 8)) {
            0 => 0.125,
            1 => 0.25,
            _ => 0.375,
        })
        .collect();
    let mut image = make_cfa(size, pixels, cfa);
    image
        .metadata
        .derived
        .set_quantization_sigma(Some(1.0 / 16.0));
    image.metadata.header.egain = Some(2.0);
    image.metadata.derived.set_domain(Some(SampleDomain {
        scale: 1000.0,
        origin: ScaleOrigin::Declared,
        pedestal: Pedestal::Removed,
        unit: None,
    }));
    let stats = FrameStats::measure(&image);
    assert_eq!(stats.sky.as_slice(), [0.125, 0.25, 0.375]);
    for (slot, level) in [0.125, 0.25, 0.375].into_iter().enumerate() {
        assert_eq!(stats.medians[slot], level, "slot {slot}");
        assert_eq!(stats.slot_noise(slot), 1.0 / 16.0, "slot {slot}");
    }
    assert_eq!(
        stats.ccd_noise(2),
        CcdNoise {
            bg: BgSplit::unflattened(0.0),
            quantization_variance: 1.0 / 256.0,
            sky: 0.375,
            electrons_per_unit: Some(2000.0),
        }
    );
    assert_eq!(stats.ccd_noise(2).at(1.0).bg, 1.0 / 256.0);
}

/// A frame whose noise follows `A·g² + S·g` across a flat whose gain rises from 1 to 3 along
/// its 512 columns measures the two terms back: `σ²` = A + S and `ρ` = A/(A + S). A mono frame
/// 256 rows tall is read by the multiresolution support over two 256² tiles, 16 k coefficients
/// a bin, whose variances carry a standard error of √(2/16k) = 1.1%; the fit extrapolates to
/// gain 1 from the lowest bin near 1.1, so 6% and 0.06 hold `σ²` and `ρ` at about five standard
/// errors. A 512² mosaic's colors are read from pairs of neighbours, 8 k a bin for red and
/// blue, whose MAD-based variance carries about twice that error, so 10% and 0.2. All read
/// noise and all sky are told apart: `ρ` at 1 and at 0.
#[test]
fn a_flat_divided_frame_splits_its_noise_by_the_flat_gain() {
    let gain = |x: usize| 1.0 + 2.0 * x as f64 / 511.0;
    let frame = |size: USize2, read: f64, sky: f64| {
        let mut rng = Rng::seeded(SEED);
        let pixels: Vec<f32> = (0..size.pixel_count())
            .map(|idx| {
                let g = gain(idx % size.width);
                let sigma = (read * g * g + sky * g).sqrt();
                (0.5 + sigma * rng.standard_normal()) as f32
            })
            .collect();
        let divisor = Buffer2::from_fn(size, |at| (1.0 / gain(at.x)) as f32);
        (pixels, divisor)
    };
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    for (read, sky) in [(1e-4f64, 1e-4f64), (2e-4, 0.0), (0.0, 2e-4)] {
        let expected_share = (read / (read + sky)) as f32;
        let check = |stats: FrameStats, variance_tolerance: f32, share_tolerance: f32| {
            for (slot, split) in stats.bg.iter().enumerate() {
                let (variance, share) = (split.variance, split.read_share);
                assert!(
                    (variance / 2e-4 - 1.0).abs() <= variance_tolerance,
                    "A {read} S {sky} slot {slot}: σ² {variance}"
                );
                assert!(
                    (share - expected_share).abs() <= share_tolerance,
                    "A {read} S {sky} slot {slot}: ρ {share}"
                );
            }
        };
        let size = USize2::new(512, 256);
        let (pixels, divisor) = frame(size, read, sky);
        let mut mono =
            LinearImage::from_interleaved(PlanarDesc::new(size, ChannelLayout::Mono), pixels);
        mono.set_flat_gain(Some(FrameGain::Shared(Arc::new(FlatGain::of_divisor(
            &divisor,
            &CfaType::Mono,
            |_| false,
        )))));
        check(FrameStats::measure(&mono), 0.06, 0.06);
        let size = USize2::new(512, 512);
        let (pixels, divisor) = frame(size, read, sky);
        let mut mosaic = make_cfa(size, pixels, cfa);
        mosaic.set_flat_gain(Some(FrameGain::Shared(Arc::new(FlatGain::of_divisor(
            &divisor,
            &cfa,
            |_| false,
        )))));
        check(FrameStats::measure(&mosaic), 0.1, 0.2);
    }
}

/// One median per channel, each over that channel alone: 5 for nine 5s and for `[1..=9]`, 20 for
/// three each of 10, 20 and 30; `[1,3,5,7]`, `[0,0,100,100]` and `[1,2,3,4]` the means of their
/// middle pair, 4, 50 and 2.5.
#[test]
fn frame_statistics_are_a_median_per_channel() {
    let mono = PlanarDesc::new((3, 3), ChannelLayout::Mono);
    let rgb = PlanarDesc::new((2, 2), ChannelLayout::Rgb);
    let cases: [(LinearImage, &[f32]); 4] = [
        (LinearImage::from_interleaved(mono, vec![5.0; 9]), &[5.0]),
        (
            LinearImage::from_interleaved(mono, (1..=9).map(|i| i as f32).collect()),
            &[5.0],
        ),
        (
            LinearImage::from_interleaved(
                mono,
                vec![10.0, 10.0, 10.0, 20.0, 20.0, 20.0, 30.0, 30.0, 30.0],
            ),
            &[20.0],
        ),
        (
            LinearImage::from_planar_channels(
                rgb,
                [
                    vec![1.0, 3.0, 5.0, 7.0],
                    vec![0.0, 0.0, 100.0, 100.0],
                    vec![1.0, 2.0, 3.0, 4.0],
                ],
            ),
            &[4.0, 50.0, 2.5],
        ),
    ];
    for (image, expected) in cases {
        assert_eq!(FrameStats::measure(&image).medians.as_slice(), expected);
    }
}

/// A channel is counted in a band of rows a worker, each of 2¹⁸ pixels at least, and the median is
/// that of a selection bit for bit, whichever the count. A plane of 1024 × 1023 holds three such
/// bands, one short of a fourth, and 1023 rows split evenly into 3 and not into 7.
#[test]
fn a_channel_is_counted_in_bands_of_rows() {
    let size = USize2::new(1024, 1023);
    assert_eq!(bands(size, 8), 3);
    assert_eq!(bands(size, 2), 2);
    assert_eq!(bands(USize2::new(1024, 1024), 8), 4);
    assert_eq!(bands(USize2::new(3, 3), 8), 1);
    assert_eq!(bands(USize2::new(1 << 20, 2), 8), 2);

    let mut rng = Rng::seeded(SEED);
    let samples: Vec<f32> = (0..size.pixel_count())
        .map(|_| (0.1 + 0.01 * rng.standard_normal()) as f32)
        .collect();
    let plane = Buffer2::new(size, samples.clone());
    let nulls = PixelFlags::from_fn(size, |idx| {
        QualityFlags::from_byte(QualityFlags::NO_DATA.byte() * u8::from(idx % 5 == 0))
    });
    for nulls in [None, nulls.as_ref()] {
        let mut measured: Vec<f32> = samples
            .iter()
            .enumerate()
            .filter(|(idx, _)| nulls.is_none() || idx % 5 != 0)
            .map(|(_, &sample)| sample)
            .collect();
        let expected = statistics::median_mut(&mut measured);
        let slot = SlotSamples {
            plane: &plane,
            color: None,
            nulls,
        };
        for bands in [1, 3, 7] {
            assert_eq!(slot.median_in_bands(bands), expected, "{bands} bands");
        }
        assert_eq!(slot.median(), expected);
    }
}

/// A frame of 3 × 3 pixels holds little but the histograms of its medians, 262 144 B each with a
/// row of 12 B, 262 156 B: its one band's, and as a mosaic one for each of its three colors, 786
/// 468 B.
#[test]
fn a_small_frame_s_measure_holds_the_histograms_of_its_medians() {
    let small = PlanarDesc::new((3, 3), ChannelLayout::Mono);
    let rggb = Mosaic::Bayer(BayerPattern::Rggb);
    for threads in [1, 8] {
        assert_eq!(FrameStats::heap_bytes(small, None, threads), 262_156);
        assert_eq!(FrameStats::heap_bytes(small, Some(rggb), threads), 786_468);
    }
}

#[test]
fn frame_statistics_are_measured_over_the_pixels_that_hold_a_measurement() {
    // Eight pixels: four real samples and four the source declared null, filled at 0. Valid 1, 3,
    // 5, 7 → median (3 + 5) / 2 = 4; all eight → (0 + 1) / 2 = 0.5, the fill's level.
    let desc = PlanarDesc::new((8, 1), ChannelLayout::Mono);
    let samples = vec![1.0f32, 3.0, 5.0, 7.0, 0.0, 0.0, 0.0, 0.0];
    let mut masked = LinearImage::from_interleaved(desc, samples.clone());
    masked.set_flags(PixelFlags::of_non_finite(
        desc.size(),
        &[&[0.0, 0.0, 0.0, 0.0, f32::NAN, f32::NAN, f32::NAN, f32::NAN]],
    ));

    assert_eq!(FrameStats::measure(&masked).medians[0], 4.0);
    let plain = LinearImage::from_interleaved(desc, samples);
    assert_eq!(FrameStats::measure(&plain).medians[0], 0.5);

    // Nothing measured anywhere has no statistics to report, and asking for the median of an empty
    // set would panic rather than say so.
    let mut all_null = LinearImage::from_interleaved(desc, vec![4.0; 8]);
    all_null.set_flags(PixelFlags::of_non_finite(desc.size(), &[&[f32::NAN; 8]]));
    let empty = FrameStats::measure(&all_null);
    assert_eq!(empty.medians[0], 0.0);
}
