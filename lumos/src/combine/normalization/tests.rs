use common::{Buffer2, CancelToken, Libm, TempDir, USize2};
use glam::{DVec2, USizeVec2, Vec2};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::combiner::Combiner;
use crate::combine::error::StackError;
use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::MeasuredSet;
use crate::combine::normalization::common_domain::CommonDomain;
use crate::combine::normalization::norm_fit::NormFit;
use crate::combine::normalization::planned_pair::PlannedPair;
use crate::combine::normalization::*;
use crate::combine::planned_combine::PlannedFrames;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::internals::combine;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stack_frame::StackFrame;
use crate::combine::stack_frame::internals::stack_frame;
use crate::frame::admitted::Admitted;
use crate::frame::capture_conditions::CaptureConditions;
use crate::frame::frame_facts::FrameFacts;
use crate::frame::frame_norm::{BackgroundMatch, FrameNorm, GainSource, SlotNorm};
use crate::frame::frame_quality::{DropPlanes, FrameQuality};
use crate::frame::frame_stats::{FrameStats, SlotSpread};
use crate::frame_store::run_scratch::RunScratch;
use crate::frame_store::stored_frame::{FrameWrite, SetKind, StoredFrame};
use crate::frame_store::stored_layout::StoredLayout;
use crate::frame_store::stratified_samples::{SAMPLE_LIMIT, StratifiedSamples};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::bg_split::BgSplit;
use crate::internals::assertions::assert_close;
use crate::internals::cfa::make_cfa;
use crate::internals::synthetic::patterns;
use crate::internals::synthetic::sky_field::{GaussianStars, Sky, SkyField};
use crate::internals::test_rng::TestRng;
use crate::math::statistics;
use crate::math::statistics::median_mad::MedianMad;
use crate::progress::progress_monitor::ProgressMonitor;
use crate::registration::resample::warp_config::{InterpolationMethod, WarpConfig};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;

/// Statistics with one `(median, mad)` per channel and nothing else stated.
fn channel_stats(channels: &[(f32, f32)]) -> Admitted {
    let stats = FrameStats {
        medians: channels.iter().map(|&(median, _)| median).collect(),
        bg: channels
            .iter()
            .map(|&(_, mad)| statistics::internals::mad_to_sigma(mad))
            .map(BgSplit::of_sigma)
            .collect(),
        sky: channels.iter().map(|&(median, _)| median).collect(),
        spread: None,
        quantization_sigma: None,
        electrons_per_unit: None,
    };
    let facts = FrameFacts {
        domain: None,
        row_order: None,
        cfa_type: None,
        saturation_flagged: false,
        conditions: CaptureConditions::default(),
        dark_comparison: None,
        photosite_shares: None,
    };
    Admitted { stats, facts }
}

fn frame_stats(median: f32, mad: f32) -> Admitted {
    channel_stats(&[(median, mad)])
}

/// Three 5×1 RGB frames covering pixels 1..=3 alone, each channel an exact affine image of the
/// others there, with the source MADs `mads`:
///   ch0: f0 = [2,3,4], f1 = [20,30,40], f2 = [8,9,10]
///   ch1: f0 = [20,30,40], f1 = [2,3,4], f2 = [50,70,90]
///   ch2: f0 = [8,9,10], f1 = [200,300,400], f2 = [30,40,50]
fn affine_rgb_frames(mads: [f32; 3]) -> Vec<StoredFrame> {
    let desc = PlanarDesc::new((5, 1), ChannelLayout::Rgb);
    let coverage = Buffer2::new((5, 1), vec![0.0, 1.0, 1.0, 1.0, 0.0]);
    let channels = [
        [
            vec![1.0, 2.0, 3.0, 4.0, 5.0],
            vec![10.0, 20.0, 30.0, 40.0, 50.0],
            vec![3.0, 5.0, 7.0, 9.0, 11.0],
        ],
        [
            vec![10.0, 20.0, 30.0, 40.0, 50.0],
            vec![1.0, 2.0, 3.0, 4.0, 5.0],
            vec![0.0, 50.0, 70.0, 90.0, 0.0],
        ],
        [
            vec![7.0, 8.0, 9.0, 10.0, 11.0],
            vec![100.0, 200.0, 300.0, 400.0, 500.0],
            vec![20.0, 30.0, 40.0, 50.0, 60.0],
        ],
    ];
    channels
        .into_iter()
        .zip(mads)
        .map(|(channels, mad)| {
            StoredFrame::from_memory(
                LinearImage::from_planar_channels(desc, channels),
                FrameQuality::from_coverage(coverage.clone()),
                channel_stats(&[(0.0, mad); 3]),
            )
        })
        .collect()
}

/// A multiplicative normalization divides by each frame's median, so a frame at a median of 0 is
/// refused, by index and channel, rather than combined at unit gain. Uniform frames tie for the
/// reference, which frame 0 takes.
#[test]
fn a_multiplicative_norm_refuses_a_non_positive_median() {
    let measured = MeasuredSet::from_images(
        [1.0, 0.0]
            .map(|level| {
                LinearImage::from_interleaved(
                    PlanarDesc::new((16, 1), ChannelLayout::Mono),
                    vec![level; 16],
                )
            })
            .to_vec(),
        Normalization::None,
    );
    let result = NormFit {
        frames: measured.set.frames(),
        reference: 0,
        slots: measured.slots,
        cancel: &CancelToken::never(),
    }
    .norms(Normalization::Multiplicative);
    assert!(matches!(
        result,
        Err(StackError::NonPositiveMedian {
            idx: 1,
            slot: 0,
            median: 0.0
        })
    ));
}

fn norms(images: Vec<LinearImage>, normalization: Normalization) -> Vec<(f32, f32)> {
    let measured = MeasuredSet::from_images(images, Normalization::None);
    NormFit {
        frames: measured.set.frames(),
        reference: 0,
        slots: measured.slots,
        cancel: &CancelToken::never(),
    }
    .norms(normalization)
    .unwrap()
    .unwrap()
    .iter()
    .flat_map(|norm| norm.slots.iter().copied().map(gain_and_offset))
    .collect()
}

/// The gain and the offset of a norm that fitted no gradient.
fn gain_and_offset(slot: SlotNorm) -> (f32, f32) {
    let BackgroundMatch::Constant(offset) = slot.background else {
        panic!("a gradient fitted: {slot:?}");
    };
    (slot.gain, offset)
}

/// Frames whose relation is exact normalize exactly, by hand.
///
/// - Uniform frames hold no bright pixel, so nothing measures a gain: Global takes 1 and the
///   levels' difference as the offset; multiplicative takes the levels' ratio. Identical frames
///   are the identity under both.
/// - Nor do ramps, whose highest pixel lies two MADs above the median: 80 + i/2, 198 + i/16 and
///   140 + i/8 over 100 pixels take gain 1, whatever their spreads, and the offsets put the medians
///   104.75, 201.09375 and 146.1875 together: −96.34375 and −41.4375.
/// - A field of stars over a sky of five levels, seen at 1/2 and 1/4 of its signal over skies 3
///   and 5 higher, is dyadic, so each bright pixel's ratio is the gain exactly: 2 and 4, offsets
///   −2·3 and −4·5. With 16 star pixels of 100 that holds; with 15 there are too few to measure a
///   gain, and the medians 1/4 + 3 and 1/8 + 5 land on the reference's 1/2 at gain 1.
/// - Multiplicative never shifts, whatever the frames.
#[test]
fn frames_related_exactly_normalize_exactly() {
    let uniform = |values: &[f32]| {
        values
            .iter()
            .map(|&value| {
                LinearImage::from_interleaved(
                    PlanarDesc::new((16, 1), ChannelLayout::Mono),
                    vec![value; 16],
                )
            })
            .collect::<Vec<_>>()
    };
    let ramp = |count: usize, start: f32, step: f32| {
        LinearImage::from_interleaved(
            PlanarDesc::new((count, 1), ChannelLayout::Mono),
            (0..count).map(|i| start + i as f32 * step).collect(),
        )
    };
    for normalization in [Normalization::Global, Normalization::Multiplicative] {
        assert_eq!(
            norms(uniform(&[5.0; 3]), normalization),
            [(1.0, 0.0); 3],
            "{normalization:?}"
        );
    }
    assert_eq!(
        norms(uniform(&[100.0, 150.0]), Normalization::Global),
        [(1.0, 0.0), (1.0, -50.0)]
    );
    assert_eq!(
        norms(uniform(&[100.0, 200.0]), Normalization::Multiplicative),
        [(1.0, 0.0), (0.5, 0.0)]
    );
    let dyadic = || {
        vec![
            ramp(100, 80.0, 0.5),
            ramp(100, 198.0, 0.0625),
            ramp(100, 140.0, 0.125),
        ]
    };
    assert_eq!(
        norms(dyadic(), Normalization::Global),
        [(1.0, 0.0), (1.0, -96.34375), (1.0, -41.4375)]
    );
    let starred = |stars: usize| {
        [(1.0, 0.0), (0.5, 3.0), (0.25, 5.0)]
            .map(|(transparency, sky)| {
                let level = |i: usize| {
                    if i < stars {
                        64.0 + 8.0 * i as f32
                    } else {
                        (i % 5) as f32 * 0.25
                    }
                };
                LinearImage::from_interleaved(
                    PlanarDesc::new((100, 1), ChannelLayout::Mono),
                    (0..100).map(|i| level(i) * transparency + sky).collect(),
                )
            })
            .to_vec()
    };
    assert_eq!(
        norms(starred(16), Normalization::Global),
        [(1.0, 0.0), (2.0, -6.0), (4.0, -20.0)]
    );
    assert_eq!(
        norms(starred(15), Normalization::Global),
        [(1.0, 0.0), (1.0, -2.75), (1.0, -4.625)]
    );
    assert!(
        norms(dyadic(), Normalization::Multiplicative)
            .iter()
            .all(|&(_, offset)| offset == 0.0)
    );
}

/// After normalization a mean stack sits at the reference frame's level, per channel; without it,
/// between the frames. Each normalized frame equals the reference exactly here (`150·(2/3)` rounds
/// to 100 in f32), so the mean is the reference exactly.
#[test]
fn stacked_frames_land_on_the_reference_level() {
    let rgb = |values: [[f32; 3]; 2]| {
        values
            .iter()
            .map(|rgb| {
                LinearImage::from_planar_channels(
                    PlanarDesc::new((4, 1), ChannelLayout::Rgb),
                    rgb.map(|value| vec![value; 4]),
                )
            })
            .collect::<Vec<_>>()
    };
    let reference = [100.0, 200.0, 300.0];
    for (normalization, frames, expected) in [
        (
            Normalization::Global,
            rgb([reference, [120.0, 180.0, 350.0]]),
            reference,
        ),
        (
            Normalization::Multiplicative,
            rgb([reference, [150.0, 100.0, 600.0]]),
            reference,
        ),
        (
            Normalization::None,
            rgb([reference, [200.0, 300.0, 400.0]]),
            [150.0, 250.0, 350.0],
        ),
    ] {
        let product = (StackConfig {
            combine: Combine::Mean,
            normalization,
            weighting: Weighting::Equal,
            ..StackConfig::light()
        })
        .stack_images(
            frames.into_iter().map(StackFrame::from).collect(),
            ProgressMonitor::unattended(),
        )
        .unwrap();
        for (channel, &level) in expected.iter().enumerate() {
            assert_eq!(
                product.image.channel(channel).pixels(),
                &[level; 4],
                "{normalization:?} channel {channel}"
            );
        }
    }
}

/// The common domain is the coverage floor's intersection, not "coverage at all". A pixel a frame
/// barely touched is warp border fill, and measuring the photometric scale on it would compare fill
/// against data, which a `confidence > 0` intersection could never exclude.
#[test]
fn common_domain_excludes_pixels_covered_only_by_border_fill() {
    let desc = PlanarDesc::new((4, 1), ChannelLayout::Mono);
    let coverage = Buffer2::new((4, 1), vec![1.0, 0.5, 1e-4, 0.0]);
    let confidence = Buffer2::new((4, 1), vec![1.0, 2.0, 4.0, 0.0]);
    let image = LinearImage::from_interleaved(desc, vec![0.5; 4]);
    let frame = StoredFrame::from_memory(
        image,
        FrameQuality::Planes {
            coverage,
            confidence,
        },
        frame_stats(0.5, 0.1),
    );

    let whole = StoredFrame::from_memory(
        LinearImage::from_interleaved(desc, vec![0.5; 4]),
        FrameQuality::None,
        frame_stats(0.5, 0.1),
    );
    let domain = CommonDomain::build(
        [
            &FrameChunk::borrowed(&frame, 0..4),
            &FrameChunk::borrowed(&whole, 0..4),
        ],
        0,
        &CancelToken::never(),
    )
    .unwrap()
    .expect("two pixels clear the floor");
    // Full support and half support are data; 1e-4 is under the 1e-3 floor, and 0.0 is the border.
    assert!(domain.valid.get(0));
    assert!(domain.valid.get(1));
    assert!(
        !domain.valid.get(2),
        "border fill entered the common domain"
    );
    assert!(!domain.valid.get(3));
    assert_eq!(domain.sample_count, 2);

    // A frame gathered in each channel by its own drops narrows each channel's domain by its own:
    // beside a warped frame covering pixels 0 to 2, drops in pixels {0, 1, 3}, {1, 2, 3} and
    // {0, 2, 3} leave {0, 1}, {1, 2} and {0, 2}.
    let rgb = PlanarDesc::new((4, 1), ChannelLayout::Rgb);
    let warped = StoredFrame::from_memory(
        LinearImage::from_interleaved(rgb, vec![0.5; 12]),
        FrameQuality::from_coverage(Buffer2::new((4, 1), vec![1.0, 1.0, 1.0, 0.0])),
        channel_stats(&[(0.5, 0.1); 3]),
    );
    let drops = |weights: [f32; 4]| DropPlanes {
        weight: Buffer2::new((4, 1), weights.to_vec()),
        confidence: Buffer2::new((4, 1), weights.to_vec()),
    };
    let drizzled = StoredFrame::from_memory(
        LinearImage::from_interleaved(rgb, vec![0.5; 12]),
        FrameQuality::Drizzled {
            drops: [
                drops([1.0, 1.0, 0.0, 1.0]),
                drops([0.0, 1.0, 1.0, 1.0]),
                drops([1.0, 0.0, 1.0, 1.0]),
            ]
            .into_iter()
            .collect(),
        },
        channel_stats(&[(0.5, 0.1); 3]),
    );
    for (channel, expected) in [
        [true, true, false, false],
        [false, true, true, false],
        [true, false, true, false],
    ]
    .into_iter()
    .enumerate()
    {
        let domain = CommonDomain::build(
            [
                &FrameChunk::borrowed(&warped, 0..4),
                &FrameChunk::borrowed(&drizzled, 0..4),
            ],
            channel,
            &CancelToken::never(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            (0..4)
                .map(|pixel| domain.valid.get(pixel))
                .collect::<Vec<_>>(),
            expected,
            "channel {channel}"
        );
    }
}

/// Frames of one strip of 100 pixels, every fifth a star's at 64 + 8i over a sky of four
/// levels, each at its transparency over the pixels `covers` holds and 900 elsewhere, of the source
/// MADs stated.
fn star_strips(frames: &[(f32, f32, std::ops::Range<usize>)]) -> Vec<StoredFrame> {
    let desc = PlanarDesc::new((100, 1), ChannelLayout::Mono);
    // Every fifth pixel is a star's, so each stretch of the strip holds its share.
    let level = |x: usize| {
        if x.is_multiple_of(5) {
            64.0 + 8.0 * (x / 5) as f32
        } else {
            (x % 5) as f32 * 0.25
        }
    };
    frames
        .iter()
        .map(|(transparency, mad, covers)| {
            let inside = |x: usize| covers.contains(&x);
            let pixels = (0..100)
                .map(|x| {
                    if inside(x) {
                        level(x) * transparency
                    } else {
                        900.0
                    }
                })
                .collect();
            let coverage = Buffer2::from_fn((100, 1), |at| f32::from(u8::from(inside(at.x))));
            StoredFrame::from_memory(
                LinearImage::from_interleaved(desc, pixels),
                FrameQuality::from_coverage(coverage),
                frame_stats(0.0, *mad),
            )
        })
        .collect()
}

/// The stack takes its scale from the frame least noisy once normalized, whichever the fit's
/// reference is. Frame 1 is frame 0 at half the signal, as thin cloud leaves it, its noise a MAD
/// of 0.8 against frame 0's 1. Fitted to frame 1, frame 0 lands on it at gain 1/2, where its noise
/// is 1/2 against 0.8, so the norms are re-expressed on frame 0: the identity, and frame 1 at gain
/// 2, each exact; and the same fitted to frame 0.
#[test]
fn the_norms_are_rebased_on_the_least_noisy_frame_once_normalized() {
    let frames = star_strips(&[(1.0, 1.0, 0..100), (0.5, 0.8, 0..100)]);
    for normalization in [Normalization::Global, Normalization::Multiplicative] {
        for reference in 0..2 {
            let norms = NormFit {
                frames: &frames,
                reference,
                slots: Slots::new(None, 1),
                cancel: &CancelToken::never(),
            }
            .norms(normalization)
            .unwrap()
            .unwrap();
            assert_eq!(
                norms
                    .iter()
                    .map(|norm| gain_and_offset(norm.slots[0]))
                    .collect::<Vec<_>>(),
                [(1.0, 0.0), (2.0, 0.0)],
                "{normalization:?} fitted to {reference}"
            );
        }
    }
}

/// Each frame is fitted over what it shares with the reference, not over what every frame shares.
/// The reference covers the whole strip; A, at 1/2 of its signal, the first 80 pixels and B, at 1/4,
/// the last 80, so 60 are common to all; then A the first 40 and B the last 40, which share
/// nothing with each other. The gains are 1, 2 and 4 exactly either way: 80 pixels hold the 16 star
/// pixels a global gain takes, and 40 hold 8, so there the ratio of medians shows the overlap. A
/// frame that shares nothing with the reference is named.
#[test]
fn each_frame_is_fitted_over_its_own_overlap_with_the_reference() {
    let gains = |frames: &[StoredFrame], normalization| {
        NormFit {
            frames,
            reference: 0,
            slots: Slots::new(None, 1),
            cancel: &CancelToken::never(),
        }
        .norms(normalization)
        .map(|norms| {
            norms
                .unwrap()
                .iter()
                .map(|norm| gain_and_offset(norm.slots[0]))
                .collect::<Vec<_>>()
        })
    };
    let expected = [(1.0, 0.0), (2.0, 0.0), (4.0, 0.0)];
    let wide = star_strips(&[(1.0, 1.0, 0..100), (0.5, 1.0, 0..80), (0.25, 1.0, 20..100)]);
    assert_eq!(gains(&wide, Normalization::Global).unwrap(), expected);
    let apart = star_strips(&[(1.0, 1.0, 0..100), (0.5, 1.0, 0..40), (0.25, 1.0, 60..100)]);
    assert_eq!(
        gains(&apart, Normalization::Multiplicative).unwrap(),
        expected
    );

    let stray = star_strips(&[(1.0, 1.0, 0..50), (0.5, 1.0, 0..50), (0.25, 1.0, 50..100)]);
    assert!(matches!(
        gains(&stray, Normalization::Global),
        Err(StackError::NoCommonCoverage { idx: 2 })
    ));
}

/// Multiplicative and global norms over the common domain, per frame and channel in order, and a
/// cancel honoured. The domain is pixels 1..=3, where the channels' medians are frame 0: 3, 30, 7;
/// frame 1: 30, 3, 70; frame 2: 9, 300, 40. Frame 0 is the reference, and once normalized the least
/// noisy: under the ratios its `Σ(g·σ)²` is 3 against frame 1's 100.02 and frame 2's
/// `(1/9 + 1/100 + 49/1600)·25` = 3.8. Three pixels measure no gain, so the global norms are gain 1
/// and the medians' differences, and frame 0 takes the tie with frame 1.
#[test]
fn common_domain_norms_preserve_pair_order_and_honor_cancellation() {
    let desc = PlanarDesc::new((5, 1), ChannelLayout::Rgb);
    let frames = affine_rgb_frames([1.0, 1.0, 5.0]);
    let norms = |normalization| {
        NormFit {
            frames: &frames,
            reference: 0,
            slots: Slots::of_frames(&frames, desc),
            cancel: &CancelToken::never(),
        }
        .norms(normalization)
        .unwrap()
        .unwrap()
    };

    let expected_gains = [
        [1.0, 1.0, 1.0],
        [3.0 / 30.0, 30.0 / 3.0, 7.0 / 70.0],
        [3.0f32 / 9.0, 30.0 / 300.0, 7.0 / 40.0],
    ];
    for (frame_idx, frame) in norms(Normalization::Multiplicative).iter().enumerate() {
        for (channel, &gain) in expected_gains[frame_idx].iter().enumerate() {
            assert_eq!(
                frame.slots[channel],
                SlotNorm::constant(gain, 0.0),
                "frame {frame_idx} channel {channel}"
            );
        }
    }

    let expected_norms = [
        [(1.0, 0.0), (1.0, 0.0), (1.0, 0.0)],
        [(1.0, -27.0), (1.0, 27.0), (1.0, -63.0)],
        [(1.0, -6.0), (1.0, -270.0), (1.0, -33.0)],
    ];
    for (frame_idx, frame) in norms(Normalization::Global).iter().enumerate() {
        for (channel, &(gain, offset)) in expected_norms[frame_idx].iter().enumerate() {
            assert_eq!(
                frame.slots[channel],
                SlotNorm::constant(gain, offset),
                "frame {frame_idx} channel {channel}"
            );
        }
    }

    let cancel = CancelToken::new();
    cancel.cancel();
    let error = NormFit {
        frames: &frames,
        reference: 0,
        slots: Slots::of_frames(&frames, desc),
        cancel: &cancel,
    }
    .norms(Normalization::Global)
    .unwrap_err();
    assert!(matches!(error, StackError::Cancelled));
}

/// A star field seen through three frames of known gain, offset and noise: `x_k = (truth −
/// o_k)/g_k + n_k`. Frame 0 is the least noisy and so the reference, and the gain that carries
/// frame `k` onto it is `g_k`.
///
/// The frames' sky noise is unrelated to their gain — 0.006 at gain 0.8, 0.004 at 1.25 — so the
/// ratio of sky spreads misses every gain by far. The fit must find each within its own noise: a
/// bright pixel's ratio has a noise of `√(1/5² + 1/5²)` = 0.28 of itself at the most, at the 5σ
/// floor on both sides, and the median of `n` ratios `√(π/2)·0.28/√n`; the field has more than 1000
/// such pixels, which puts that under 1.2%.
///
/// The same set with one pixel of frame 2 declared blank measures over the pixels it shares with
/// the reference instead of every pixel. That moves which pixels are measured by one, not which
/// estimator runs, so the gains agree with the unblanked ones to a tenth of that.
#[test]
fn global_gains_are_recovered_from_a_star_field_and_one_blank_pixel_does_not_move_them() {
    let size = USize2::new(256, 256);
    let mut rng = TestRng::new(0x9a17);
    let stars: Vec<(Vec2, f32)> = (0..150)
        .map(|_| {
            let center = Vec2::new(
                8.0 + rng.next_f32() * (size.width - 16) as f32,
                8.0 + rng.next_f32() * (size.height - 16) as f32,
            );
            (center, 0.02 + rng.next_f32() * 0.78)
        })
        .collect();
    let sky = Sky {
        level: 0.1,
        noise: None,
        clamp: false,
    };
    let truth = SkyField::render(
        size,
        sky,
        GaussianStars {
            sigma: 1.5,
            peaks: &stars,
        },
    )
    .pixels;
    let desc = PlanarDesc::new((size.width, size.height), ChannelLayout::Mono);
    let settings = [
        (1.0f32, 0.0f32, 0.002f32),
        (0.8, 0.02, 0.006),
        (1.25, -0.03, 0.004),
    ];
    let images: Vec<LinearImage> = settings
        .iter()
        .enumerate()
        .map(|(k, &(gain, offset, noise))| {
            let mut pixels: Vec<f32> = truth
                .pixels()
                .iter()
                .map(|&t| (t - offset) / gain)
                .collect();
            patterns::add_gaussian_noise(&mut pixels, noise, 100 + k as u64);
            LinearImage::from_interleaved(desc, pixels)
        })
        .collect();
    let stored = |blank: Option<usize>| -> Vec<StoredFrame> {
        images
            .iter()
            .enumerate()
            .map(|(k, image)| {
                let quality = match blank {
                    Some(pixel) if k == 2 => {
                        let mut coverage = vec![1.0; size.pixel_count()];
                        coverage[pixel] = 0.0;
                        FrameQuality::from_coverage(Buffer2::new(size, coverage))
                    }
                    _ => FrameQuality::None,
                };
                StoredFrame::from_memory(image.clone(), quality, Admitted::measure(image))
            })
            .collect()
    };
    let gains = |frames: &[StoredFrame]| -> Vec<f32> {
        NormFit {
            frames,
            reference: 0,
            slots: Slots::of_frames(frames, desc),
            cancel: &CancelToken::never(),
        }
        .norms(Normalization::Global)
        .unwrap()
        .unwrap()
        .iter()
        .map(|norm| norm.slots[0].gain)
        .collect()
    };

    let full = gains(&stored(None));
    let blanked = gains(&stored(Some(100 * size.width + 100)));
    assert_eq!(
        (full[0], blanked[0]),
        (1.0, 1.0),
        "frame 0 is the reference"
    );
    for k in 1..3 {
        let expected = f64::from(settings[k].0);
        assert_close!(f64::from(full[k]), expected, 0.012 * expected);
        assert_close!(f64::from(blanked[k]), f64::from(full[k]), 0.0012 * expected);
    }
}

/// Equal exposures of one field keep equal gains, whatever their noise drew: over 12 seeds, 100
/// stars of 256 × 256 seen twice at one gain fit within 5% of 1. Of no stars at all nothing is
/// bright in both, so the gain is 1 exactly.
#[test]
fn equal_exposures_get_equal_gains() {
    let size = USize2::new(256, 256);
    let desc = PlanarDesc::new((size.width, size.height), ChannelLayout::Mono);
    let gain = |stars: &[(Vec2, f32)], seed: u64| {
        let sky = Sky {
            level: 0.1,
            noise: None,
            clamp: false,
        };
        let field = GaussianStars {
            sigma: 1.5,
            peaks: stars,
        };
        let truth = SkyField::render(size, sky, field).pixels;
        let frames = [0, 1].map(|frame| {
            let mut pixels = truth.pixels().to_vec();
            patterns::add_gaussian_noise(&mut pixels, 0.005, 2 * seed + frame);
            let image = LinearImage::from_interleaved(desc, pixels);
            let admitted = Admitted::measure(&image);
            StoredFrame::from_memory(image, FrameQuality::None, admitted)
        });
        let norms = NormFit {
            frames: &frames,
            reference: 0,
            slots: Slots::of_frames(&frames, desc),
            cancel: &CancelToken::never(),
        }
        .norms(Normalization::Global)
        .unwrap()
        .unwrap();
        // One of the two is the identity: the other's gain, or its inverse.
        norms[0].slots[0].gain / norms[1].slots[0].gain
    };
    for seed in 0..12 {
        let mut rng = TestRng::new(1000 + seed);
        let stars: Vec<(Vec2, f32)> = (0..100)
            .map(|_| {
                let mut at = || 8.0 + rng.next_f32() * 240.0;
                let center = Vec2::new(at(), at());
                (center, 0.02 + rng.next_f32() * 0.3)
            })
            .collect();
        assert_close!(gain(&stars, seed), 1.0, 0.05, "seed {seed}");
        assert_eq!(gain(&[], seed), 1.0, "a blank field, seed {seed}");
    }
}

/// Past `SAMPLE_LIMIT` measured pixels the samples are those of rank `⌊k·n/m⌋`. Over 800 000 pixels
/// with no domain the k-th of 262 144 is `⌊k·3.0518⌋`: 0, 3, 6, 9, …, and 799 996 last. Over a
/// domain of the 400 000 even pixels the rank is `⌊k·1.5259⌋` — 0, 1, 3, 4 — and the pixel twice
/// that: 0, 2, 6, 8, …, 799 996 last. Ten pixels are under the limit: every one.
///
/// A 4096×256 RGGB mosaic, sampled as one plane, would take every 4th pixel: even columns only, red
/// and the green of the red rows. Each color is drawn by rank among its own photosites instead:
/// red's and blue's 262 144 are all taken, and every second of green's 524 288, 1024 a row, half of
/// them on each green phase.
#[test]
fn samples_spread_evenly_by_rank_past_the_limit() {
    let cancel = CancelToken::never();
    let pixel_count = 800_000;
    let check = |idxs: Vec<usize>, first: [usize; 4], last: usize| {
        assert_eq!(idxs.len(), SAMPLE_LIMIT);
        assert_eq!(idxs[..4], first);
        assert_eq!(idxs[idxs.len() - 1], last);
        assert!(idxs.is_sorted() && idxs.windows(2).all(|pair| pair[0] < pair[1]));
    };
    let every = |size: USize2| {
        StratifiedSamples::new(size, None, 0)
            .idxs()
            .collect::<Vec<_>>()
    };
    check(every(USize2::new(pixel_count, 1)), [0, 3, 6, 9], 799_996);

    let even = Buffer2::from_fn((pixel_count, 1), |at| if at.x % 2 == 0 { 1.0 } else { 0.0 });
    let frame = StoredFrame::from_memory(
        LinearImage::from_interleaved(
            PlanarDesc::new((pixel_count, 1), ChannelLayout::Mono),
            vec![0.5; pixel_count],
        ),
        FrameQuality::from_coverage(even),
        frame_stats(0.5, 0.1),
    );
    let chunk = FrameChunk::borrowed(&frame, 0..pixel_count);
    let domain = CommonDomain::build([&chunk, &chunk], 0, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(domain.sample_count, 400_000);
    let mut idxs = Vec::new();
    domain.stratified_idxs(&mut idxs, &cancel).unwrap();
    check(idxs, [0, 2, 6, 8], 799_996);

    assert_eq!(every(USize2::new(10, 1)), (0..10).collect::<Vec<_>>());

    let size = USize2::new(4096, 256);
    let rggb = Mosaic::Bayer(BayerPattern::Rggb);
    for (slot, expected) in [
        [262_144, 0, 0, 0],
        [0, 131_072, 131_072, 0],
        [0, 0, 0, 262_144],
    ]
    .into_iter()
    .enumerate()
    {
        let mut phases = [0; 4];
        for idx in StratifiedSamples::new(size, Some(rggb), slot).idxs() {
            phases[(idx / 4096 % 2) * 2 + idx % 2] += 1;
        }
        assert_eq!(
            phases, expected,
            "slot {slot}: R, Gr, Gb, B photosites sampled"
        );
    }
}

/// Twilight flats drift in color: three RGGB flats whose red, green and blue scale by (1, 1, 1),
/// (2, 1, 4) and (1/2, 2, 2) over one 16×16 pattern of levels `1/4 + (37i mod 64)/1024`. Every
/// level and scale is dyadic, so each frame's color medians are the pattern's times its scales,
/// exactly. Frame 0 has the lowest noise in every color and is the reference; a multiplicative
/// norm per color is the ratio of scales: (1/2, 1, 1/4) and (2, 1/2, 1/2). One norm per frame
/// would leave two colors of every frame off the reference, which a σ-clip of the flat preset
/// reads as outliers. Normalized per color, the three frames are the reference to the bit: every
/// pixel keeps all three, a survivor weight of 3, and the master is frame 0.
#[test]
fn twilight_flats_normalize_per_color() {
    let size = USize2::new(16, 16);
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let pattern: Vec<f32> = (0..size.pixel_count())
        .map(|idx| 0.25 + (37 * idx % 64) as f32 / 1024.0)
        .collect();
    let scales = [[1.0, 1.0, 1.0], [2.0, 1.0, 4.0], [0.5, 2.0, 2.0]];
    let images: Vec<CfaImage> = scales
        .iter()
        .map(|scale: &[f32; 3]| {
            let pixels = pattern
                .iter()
                .enumerate()
                .map(|(idx, &level)| {
                    let color = cfa.slot_at(USizeVec2::new(idx % 16, idx / 16));
                    level * scale[color]
                })
                .collect();
            make_cfa(size, pixels, cfa)
        })
        .collect();
    let reference = images[0].data().pixels().to_vec();
    let measured = MeasuredSet::from_images(images, Normalization::Multiplicative);
    let expected = [[1.0, 1.0, 1.0], [0.5, 1.0, 0.25], [2.0, 0.5, 0.5]];
    let norms = measured.norms.as_ref().expect("a fitted normalization");
    for (frame, gains) in expected.iter().enumerate() {
        let slots: Vec<SlotNorm> = gains
            .iter()
            .map(|&gain| SlotNorm::constant(gain, 0.0))
            .collect();
        assert_eq!(norms[frame].slots.as_slice(), slots, "frame {frame}");
    }

    let product = Combiner::checked(StackConfig::flat())
        .unwrap()
        .reduce(&measured)
        .unwrap();
    assert_eq!(product.image.channel(0).pixels(), reference);
    let weight = product
        .weight
        .expect("the flat preset keeps the weight plane");
    assert!(
        weight
            .map
            .channel(0)
            .pixels()
            .iter()
            .all(|&weight| weight == 3.0),
        "a frame was rejected"
    );
}

/// A frame of no quality written to disk gathers each slot's normalization samples as it goes, so
/// a global normalization reads none of its planes again; the samples are its plane at the
/// stratified indices, and the norms, gradients among them, the resident frames give, bit for bit.
/// Four frames of independent noise at different gains and offsets, every 97th pixel a star's, as
/// RGB and as an RGGB mosaic, each 512×600, past the sample limit for every slot of the RGB frames,
/// and under it for the mosaic's colors.
#[test]
fn spilled_unwarped_frames_normalize_from_their_stored_samples() {
    let size = USize2::new(512, 600);
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let pixels = |frame: usize, channel: usize| -> Vec<f32> {
        let mut rng = TestRng::new(frame as u64 * 3 + channel as u64);
        let gain = 1.0 + 0.25 * frame as f32;
        (0..size.pixel_count())
            .map(|idx| {
                let level = 0.2 + 0.1 * channel as f32 + (idx % 512) as f32 / 5120.0;
                let star = if idx % 97 == 0 { 0.4 } else { 0.0 };
                (level + star) * gain + 0.01 * frame as f32 + 0.01 * (rng.next_f32() - 0.5)
            })
            .collect()
    };
    let scratch = TempDir::new("normalization_stored_samples");
    let run_scratch = RunScratch::create(&scratch.join("run")).unwrap();
    let check = |frames: Vec<StoredFrame>, spilled: Vec<StoredFrame>, desc, mosaic| {
        let slots = Slots::of_frames(&frames, desc);
        for frame in &spilled {
            let samples = frame
                .samples
                .as_ref()
                .expect("a frame of no quality on disk");
            assert_eq!(samples.len(), slots.count());
            let mut expected = Vec::new();
            for (slot, stored) in samples.iter().enumerate() {
                StratifiedSamples::new(desc.size(), mosaic, slot).gather(
                    frame.image.channels[slots.channel(slot)].chunk(0..size.pixel_count()),
                    &mut expected,
                );
                assert_eq!(stored.chunk(0..stored.samples()), expected, "slot {slot}");
            }
        }
        let norms = |frames: &[StoredFrame]| {
            NormFit {
                frames,
                reference: 0,
                slots,
                cancel: &CancelToken::never(),
            }
            .norms(Normalization::Global)
            .unwrap()
            .unwrap()
        };
        let resident = norms(&frames);
        assert_eq!(resident, norms(&spilled));
        assert!(
            resident[1..]
                .iter()
                .flat_map(|norm| &norm.slots)
                .all(|slot| matches!(slot.background, BackgroundMatch::Quadratic(_))),
            "{resident:?}"
        );
    };

    let rgb = |frame| {
        LinearImage::from_planar_channels(
            PlanarDesc::new(size, ChannelLayout::Rgb),
            (0..3).map(|channel| pixels(frame, channel)),
        )
    };
    let store = |image: &LinearImage| {
        FrameWrite {
            image,
            quality: FrameQuality::None,
            set: SetKind::Unwarped,
            admitted: Admitted::measure(image),
        }
        .write(&run_scratch)
        .unwrap()
    };
    check(
        (0..4)
            .map(|frame| StackFrame::from(rgb(frame)))
            .map(|frame| StoredFrame::from_memory(frame.image, frame.quality, frame.admitted))
            .collect(),
        (0..4).map(|frame| store(&rgb(frame))).collect(),
        PlanarDesc::new(size, ChannelLayout::Rgb),
        None,
    );

    let mosaic = |frame| make_cfa(size, pixels(frame, 0), rggb);
    check(
        (0..4)
            .map(|frame| {
                let image = mosaic(frame);
                let stats = Admitted::measure(&image);
                StoredFrame::from_memory(image, FrameQuality::None, stats)
            })
            .collect(),
        (0..4)
            .map(|frame| {
                let image = mosaic(frame);
                FrameWrite {
                    image: &image,
                    quality: FrameQuality::None,
                    set: SetKind::Unwarped,
                    admitted: Admitted::measure(&image),
                }
                .write(&run_scratch)
                .unwrap()
            })
            .collect(),
        PlanarDesc::new(size, ChannelLayout::Mono),
        rggb.mosaic(),
    );
}

/// Frames gathered in each channel by their own drops are normalized pair by pair: each against the
/// reference over the pixels both reached in that channel. Three 8×1 RGB frames, the reference
/// (frame 2, the quietest) reaching pixels 1 to 6 in every channel at `r = (x + 1)(c + 1)`, frame 0
/// at `2r + 1` and frame 1 at `r/2 − 1/4`. In channels 0 and 2 frame 0 reaches pixels 0 to 3 and
/// frame 1 pixels 4 to 7, in channel 1 the other way round: no pixel is reached by all three in any
/// channel, which a common domain would refuse, while every pair shares three.
///
/// Three pixels measure no gain, so Global puts the pair's medians, the middle pixel of each three,
/// on each other at gain 1: offset `r_mid − (a·r_mid + b)` for a frame at `a·r + b`. Multiplicative
/// divides them: `r_mid / (a·r_mid + b)`. Each frame's spread is its noise and its source median 0,
/// so no frame has a scale or a level of its own and the pairs stand alone. Frame 2, of MAD 1
/// against the others' 3, stays the least noisy once normalized.
#[test]
fn per_channel_frames_are_normalized_pair_by_pair() {
    let desc = PlanarDesc::new((8, 1), ChannelLayout::Rgb);
    let reference = |c: usize, x: usize| ((x + 1) * (c + 1)) as f32;
    let affine = [(2.0f32, 1.0f32), (0.5, -0.25)];
    let reaches = |frame: usize, channel: usize| -> std::ops::Range<usize> {
        match (frame, channel % 2) {
            (2, _) => 1..7,
            (0, 0) | (1, 1) => 0..4,
            _ => 4..8,
        }
    };
    let frames: Vec<StoredFrame> = (0..3)
        .map(|frame| {
            let value = |c: usize, x: usize| match frame {
                2 => reference(c, x),
                _ => affine[frame].0 * reference(c, x) + affine[frame].1,
            };
            let planes: Vec<Vec<f32>> = (0..3)
                .map(|c| {
                    (0..8)
                        .map(|x| {
                            if reaches(frame, c).contains(&x) {
                                value(c, x)
                            } else {
                                0.0
                            }
                        })
                        .collect()
                })
                .collect();
            let drops = (0..3)
                .map(|c| {
                    let reached = Buffer2::from_fn((8, 1), |at| {
                        f32::from(u8::from(reaches(frame, c).contains(&at.x)))
                    });
                    DropPlanes {
                        weight: reached.clone(),
                        confidence: reached,
                    }
                })
                .collect();
            let mad = if frame == 2 { 1.0 } else { 3.0 };
            let mut admitted = channel_stats(&[(0.0, mad); 3]);
            let stats = &mut admitted.stats;
            stats.spread = Some(
                stats
                    .bg
                    .iter()
                    .map(|&bg| SlotSpread {
                        sigma: bg.sigma(),
                        samples: 4096,
                    })
                    .collect(),
            );
            StoredFrame::from_memory(
                LinearImage::from_planar_channels(desc, planes),
                FrameQuality::Drizzled { drops },
                admitted,
            )
        })
        .collect();
    let norms = |normalization| {
        NormFit {
            frames: &frames,
            reference: 2,
            slots: Slots::of_frames(&frames, desc),
            cancel: &CancelToken::never(),
        }
        .norms(normalization)
        .unwrap()
        .unwrap()
    };

    let global = norms(Normalization::Global);
    let multiplicative = norms(Normalization::Multiplicative);
    for (frame, &(a, b)) in affine.iter().enumerate() {
        for c in 0..3 {
            let shared = reaches(frame, c);
            let middle = reference(c, shared.start.max(1) + 1);
            assert_eq!(
                global[frame].slots[c],
                SlotNorm::constant(1.0, middle - (a * middle + b)),
                "frame {frame} channel {c}: global"
            );
            assert_eq!(
                multiplicative[frame].slots[c],
                SlotNorm::constant(middle / (a * middle + b), 0.0),
                "frame {frame} channel {c}: multiplicative"
            );
        }
    }
    assert!(
        global[2]
            .slots
            .iter()
            .all(|&slot| slot == SlotNorm::IDENTITY)
    );
}

/// Frames gathered per channel of which some pair shares no pixel are normalized one by one, from
/// their source statistics: three 4×1 RGB frames, each reaching one pixel of its own in every
/// channel, so no pixel is shared at all. The scale is `√(spread² − σ²)`, chosen on 3-4-5 triangles
/// so every figure is exact: the reference (frame 0, the quietest) has median 2, σ 0.375 and
/// spread 0.625, a scale of 0.5; frame 1 median 8, σ 3, spread 5, a scale of 4; frame 2 median 4,
/// σ 0.75, spread 1.25, a scale of 1.
///
/// Global: gain `0.5/4 = 0.125`, offset `2 − 8·0.125 = 1`; and `0.5`, `2 − 4·0.5 = 0`.
/// Multiplicative: `2/8 = 0.25` and `2/4 = 0.5`. A frame whose spread is its noise holds no signal
/// to scale by and is named; so is one whose excess stays inside three standard errors of the
/// estimate, `3·σ²·√(5.442·2/n)`: at σ 3 over 4096 samples, 1.392, which a spread of 3.2 (an excess
/// of 1.24) does not clear.
#[test]
fn per_channel_frames_sharing_no_pixel_are_normalized_one_by_one() {
    let desc = PlanarDesc::new((4, 1), ChannelLayout::Rgb);
    let frame = |reached: usize, median: f32, noise: f32, spread: f32| {
        let mut admitted = channel_stats(&[(median, 0.0); 3]);
        let stats = &mut admitted.stats;
        stats.bg = [BgSplit::of_sigma(noise); 3].into_iter().collect();
        stats.spread = Some(
            [SlotSpread {
                sigma: spread,
                samples: 4096,
            }; 3]
                .into_iter()
                .collect(),
        );
        let plane: Vec<f32> = (0..4)
            .map(|x| if x == reached { median } else { 0.0 })
            .collect();
        let drops = (0..3)
            .map(|_| {
                let reach = Buffer2::from_fn((4, 1), |at| f32::from(u8::from(at.x == reached)));
                DropPlanes {
                    weight: reach.clone(),
                    confidence: reach,
                }
            })
            .collect();
        StoredFrame::from_memory(
            LinearImage::from_planar_channels(desc, vec![plane; 3]),
            FrameQuality::Drizzled { drops },
            admitted,
        )
    };
    let norms = |frames: &[StoredFrame], normalization| {
        NormFit {
            frames,
            reference: 0,
            slots: Slots::of_frames(frames, desc),
            cancel: &CancelToken::never(),
        }
        .norms(normalization)
    };
    let frames = [
        frame(0, 2.0, 0.375, 0.625),
        frame(1, 8.0, 3.0, 5.0),
        frame(2, 4.0, 0.75, 1.25),
    ];
    let expect = |normalization, expected: [(f32, f32); 3]| {
        let measured = norms(&frames, normalization).unwrap().unwrap();
        for (idx, (norm, (gain, offset))) in measured.iter().zip(expected).enumerate() {
            assert!(
                norm.slots
                    .iter()
                    .all(|&slot| slot == SlotNorm::constant(gain, offset)),
                "frame {idx} under {normalization:?}: {:?}",
                norm.slots
            );
        }
    };
    expect(
        Normalization::Global,
        [(1.0, 0.0), (0.125, 1.0), (0.5, 0.0)],
    );
    expect(
        Normalization::Multiplicative,
        [(1.0, 0.0), (0.25, 0.0), (0.5, 0.0)],
    );

    for (spread, case) in [(3.0, "no excess"), (3.2, "an excess inside the error")] {
        let flat = [frame(0, 2.0, 0.375, 0.625), frame(1, 8.0, 3.0, spread)];
        let error = norms(&flat, Normalization::Global).unwrap_err();
        assert!(
            matches!(
                error,
                StackError::NoSignalScale {
                    idx: 1,
                    slot: 0,
                    ..
                }
            ),
            "{case}: {error:?}"
        );
    }
}

/// What one frame's fit holds, counted by hand for frames of 100 × 100.
///
/// A mono slot samples all 10 000 pixels; a pair's mask is a row of 10 000 bits padded to 79 × 128,
/// 1264 B; a median's histogram is 2¹⁶ counts of 4 bytes, 262 144 B. A global fit holds the slot's
/// indices, both frames' samples and one copy at 8 + 3·4 bytes a sample, 200 000 B; and for its
/// background 4 bytes a sample, 24 + 72 + 72 bytes for each of its 2 × 2 tiles, in the sums, the
/// tiles and the fit's rows, and 5 starts of 8 bytes, 40 712 B: 504 120 in all. A ratio of medians
/// gathers no samples: 263 408.
///
/// An RGGB mosaic's largest slot has 5000 photosites, 100 000 B and 20 712 B, and a color narrows
/// the pair's mask in one of its own: 2528 + 262 144 + 120 712 = 385 384.
///
/// No more workers hold a pair than there are frames.
#[test]
fn the_working_set_is_what_the_measurement_holds() {
    let mono = Slots::new(None, 1);
    let rggb = Slots::new(Some(Mosaic::Bayer(BayerPattern::Rggb)), 1);
    let desc = PlanarDesc::new((100, 100), ChannelLayout::Mono);
    for (slots, normalization, expected) in [
        (mono, Normalization::Global, 504_120),
        (mono, Normalization::Multiplicative, 263_408),
        (mono, Normalization::None, 0),
        (rggb, Normalization::Global, 385_384),
    ] {
        let pair = PlannedPair {
            desc,
            slots,
            normalization,
        };
        assert_eq!(pair.heap_bytes(), expected, "{slots:?}, {normalization:?}");
        let planned = Combiner::checked(StackConfig {
            normalization,
            ..StackConfig::light()
        })
        .unwrap()
        .planned();
        for (workers, held) in [(1, 1), (2, 2), (8, 3)] {
            let frames = PlannedFrames {
                count: 3,
                desc,
                layout: StoredLayout::decoded(desc),
                slots,
                coverage_planes: 1,
                workers,
            };
            let [normalize, _] = planned.stages(frames, 0);
            assert_eq!(normalize.held_bytes, held * expected, "{workers} workers");
        }
    }
}

#[test]
fn normalization_fits_a_masked_set_over_the_pixels_they_all_reached() {
    // A masked frame is partially covering, which sends normalization down the path that
    // re-measures over the pixels every frame *shares* instead of each frame's own. Those differ
    // when two frames are masked in different places and a gradient spans them.
    //
    // 1x6, holes at opposite ends, and the second frame ten times the first:
    //
    //   frame 0 = [1, 2, 3, 4, ·, ·]   valid median 2.5, MAD 1
    //   frame 1 = [·, ·, 30, 40, 50, 60]   valid median 45, MAD 10
    //
    // Frame 0 is the reference, being the quieter. Multiplicative scales frame 1 by
    // `reference_median / frame_median`:
    //
    //   over the shared pixels 2 and 3, that is 3.5 / 35 = 0.1, which puts frame 1's 30..60 onto
    //   frame 0's 3..6 and reconstructs the ramp;
    //   over each frame's own valid pixels it is 2.5 / 45 ≈ 0.056, which would land pixel 2 at
    //   about 2.3 instead of 3.
    //
    // So an exact `[1, 2, 3, 4, 5, 6]` is the fit over the shared pixels: 3.5/35 rounds to the
    // f32 0.1, and 30 … 60 times that round back to 3 … 6.
    let desc = PlanarDesc::new((6, 1), ChannelLayout::Mono);
    let mut low = LinearImage::from_interleaved(desc, vec![1.0, 2.0, 3.0, 4.0, 900.0, 900.0]);
    low.set_flags(PixelFlags::of_non_finite(
        desc.size(),
        &[&[0.0, 0.0, 0.0, 0.0, f32::NAN, f32::NAN]],
    ));
    let mut high = LinearImage::from_interleaved(desc, vec![900.0, 900.0, 30.0, 40.0, 50.0, 60.0]);
    high.set_flags(PixelFlags::of_non_finite(
        desc.size(),
        &[&[f32::NAN, f32::NAN, 0.0, 0.0, 0.0, 0.0]],
    ));
    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::Multiplicative,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };

    let stacked = combine(vec![StackFrame::from(low), StackFrame::from(high)], &config).unwrap();
    assert_eq!(
        stacked.image.channel(0).pixels(),
        &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    );

    // With no pixel every frame reached there is nothing to fit on, which is named, not divided
    // by.
    let mut all_null = LinearImage::from_interleaved(desc, vec![10.0; 6]);
    all_null.set_flags(PixelFlags::of_non_finite(desc.size(), &[&[f32::NAN; 6]]));
    assert!(matches!(
        combine(
            vec![
                StackFrame::from(all_null),
                StackFrame::from(LinearImage::from_interleaved(desc, vec![20.0; 6])),
            ],
            &config
        )
        .unwrap_err(),
        StackError::NoCommonCoverage { idx: 1 }
    ));
}

/// Two warped frames that share no pixel cannot be normalized, but combine without it: each
/// pixel is the one frame that reached it, and the third, which neither reached, is 0 and flagged
/// `NO_DATA` although neither frame carries a flag.
#[test]
fn only_normalization_requires_common_coverage() {
    let desc = PlanarDesc::new((3, 1), ChannelLayout::Mono);
    let frames = || {
        vec![
            stack_frame(
                LinearImage::from_interleaved(desc, vec![1.0, 2.0, 5.0]),
                FrameQuality::from_coverage(Buffer2::new((3, 1), vec![1.0, 0.0, 0.0])),
            ),
            stack_frame(
                LinearImage::from_interleaved(desc, vec![3.0, 4.0, 6.0]),
                FrameQuality::from_coverage(Buffer2::new((3, 1), vec![0.0, 1.0, 0.0])),
            ),
        ]
    };
    let error = combine(
        frames(),
        &StackConfig {
            normalization: Normalization::Global,
            weighting: Weighting::Equal,
            ..StackConfig::light()
        },
    )
    .unwrap_err();
    assert!(matches!(error, StackError::NoCommonCoverage { idx: 1 }));

    let product = combine(
        frames(),
        &StackConfig {
            normalization: Normalization::None,
            weighting: Weighting::Equal,
            ..StackConfig::light()
        },
    )
    .unwrap();
    assert_eq!(product.image.channel(0).pixels(), &[1.0, 4.0, 0.0]);
    let flags = product.image.flags().unwrap();
    assert_eq!(
        (0..3).map(|idx| flags.at(idx)).collect::<Vec<_>>(),
        [
            QualityFlags::default(),
            QualityFlags::default(),
            QualityFlags::NO_DATA
        ]
    );
}

/// Registered frames normalize on their paired pixels. One star field seen twice: frame A as it is
/// with sky noise 0.002, frame B at 0.8 of the signal with three times the noise, rendered a pixel
/// to the right and warped back onto A's grid by a whole-pixel translation — a copy, not an
/// interpolation, whose coverage plane puts the fit on the pixels both frames reach. A is the
/// reference, and the gain carrying B onto it is 1/0.8 = 1.25; the ratio of sky spreads would read
/// 1/3. At the 5σ floor a bright pixel's ratio has a noise of 0.28 at the most, and the median of
/// the more than 400 the stars hold one of `√(π/2)·0.28/√400` = 1.8%.
#[test]
fn registered_global_normalization_uses_paired_signal_samples() {
    let size = USize2::new(128, 128);
    let desc = PlanarDesc::new((size.width, size.height), ChannelLayout::Mono);
    let mut rng = TestRng::new(0x5ca1e);
    let stars: Vec<(Vec2, f32)> = (0..60)
        .map(|_| {
            let center = Vec2::new(
                8.0 + rng.next_f32() * (size.width - 16) as f32,
                8.0 + rng.next_f32() * (size.height - 16) as f32,
            );
            (center, 0.05 + rng.next_f32() * 0.7)
        })
        .collect();
    let sky = Sky {
        level: 0.1,
        noise: None,
        clamp: false,
    };
    let field = |shift: f32, gain: f32, noise: f32, seed: u64| {
        let shifted: Vec<(Vec2, f32)> = stars
            .iter()
            .map(|&(center, peak)| (center + Vec2::new(shift, 0.0), peak))
            .collect();
        let mut pixels: Vec<f32> = SkyField::render(
            size,
            sky,
            GaussianStars {
                sigma: 1.5,
                peaks: &shifted,
            },
        )
        .pixels
        .pixels()
        .iter()
        .map(|&value| value * gain)
        .collect();
        patterns::add_gaussian_noise(&mut pixels, noise, seed);
        LinearImage::from_interleaved(desc, pixels)
    };
    let a = field(0.0, 1.0, 0.002, 1);
    let b = field(1.0, 0.8, 0.006, 2);
    let mads = [&a, &b]
        .map(|image| f64::from(MedianMad::of_mut(&mut image.channel(0).pixels().to_vec()).mad));
    let params = WarpConfig::with_method(InterpolationMethod::Bilinear);
    let warped_b = params.warp(
        &b,
        &WarpTransform::from(Transform::translation(DVec2::new(1.0, 0.0))),
    );
    let measured = MeasuredSet::from_frames(
        vec![StackFrame::from(a), StackFrame::registered(&b, warped_b)],
        Normalization::Global,
    );
    let norms = measured.norms.as_ref().unwrap();
    let gain = f64::from(norms[1].slots[0].gain);

    assert_eq!(norms[0].slots[0].gain, 1.0, "frame A is the reference");
    assert_close!(gain, 1.25, 0.018 * 1.25);
    assert!(
        mads[0] / mads[1] < 0.5,
        "premise: the sky spreads alone must miss the gain"
    );
}

/// Two frames of one sky, a plane of 0.01 across and −0.02 down apart, over a level of 0.1: with
/// no star to give a gain, the norm is gain 1 and that plane, to the f32 rounding of the samples.
/// 512 × 384 pixels are 48 tiles of background.
#[test]
fn a_gradient_between_two_frames_is_fitted() {
    let desc = PlanarDesc::new((512, 384), ChannelLayout::Mono);
    let frame = |du: f64, dv: f64| {
        let level = |idx: usize| {
            let u = ((idx % 512) as f64 + 0.5) / 512.0 - 0.5;
            let v = ((idx / 512) as f64 + 0.5) / 384.0 - 0.5;
            (0.1 + du * u + dv * v) as f32
        };
        LinearImage::from_interleaved(desc, (0..desc.pixel_count()).map(level).collect())
    };
    let measured = MeasuredSet::from_images(
        vec![frame(0.0, 0.0), frame(0.01, -0.02)],
        Normalization::None,
    );
    let norms = NormFit {
        frames: measured.set.frames(),
        reference: 0,
        slots: measured.slots,
        cancel: &CancelToken::never(),
    }
    .norms(Normalization::Global)
    .unwrap()
    .unwrap();
    // The two tie for the least noise, which the reference takes.
    assert_eq!(norms[0].slots[0], SlotNorm::IDENTITY);
    assert_eq!(norms[1].source, GainSource::Assumed);
    let SlotNorm { gain, background } = norms[1].slots[0];
    assert_eq!(gain, 1.0);
    let BackgroundMatch::Quadratic(terms) = background else {
        panic!("{background:?}");
    };
    for (term, expected) in terms.into_iter().zip([0.0, -0.01, 0.02, 0.0, 0.0, 0.0]) {
        assert_close!(term, expected, 1e-6, "{terms:?}");
    }
}

/// Twenty exposures under a gradient of 10% of the sky that turns once around: at the edge the
/// frames lie up to 7 of their σ from each other. Fitted, the stack is as clean in its corner as in
/// its middle, within a tenth: the RMS over 64 × 64 pixels, whose own error is 1.1%, about their
/// mean once the reference's sky, which the stack keeps, is taken off.
///
/// And a trail there is told from the sky: 64 pixels of the first row of one frame 10σ above it are
/// rejected, and their mean lies within four of its errors, `σ/√(19·64)`, of the corner's. Kept, as
/// the spread of unfitted gradients keeps them, they would raise it by 10σ/20, 17 of those errors.
#[test]
fn a_turning_gradient_leaves_the_corners_as_clean_as_the_middle() {
    let (width, height) = (512, 384);
    let desc = PlanarDesc::new((width, height), ChannelLayout::Mono);
    let sky = |frame: usize, idx: usize| {
        let u = (idx % width) as f32 / width as f32 - 0.5;
        let v = (idx / width) as f32 / height as f32 - 0.5;
        let turn = frame as f32 * std::f32::consts::TAU / 20.0;
        let (sin, cos) = turn.libm_sin_cos();
        0.1 * (1.0 + 0.1 * (u * cos + v * sin))
    };
    let frames = (0..20)
        .map(|frame| {
            let mut pixels: Vec<f32> = (0..desc.pixel_count()).map(|idx| sky(frame, idx)).collect();
            patterns::add_gaussian_noise(&mut pixels, 0.001, frame as u64);
            if frame == 7 {
                for pixel in &mut pixels[..64] {
                    *pixel += 0.01;
                }
            }
            StackFrame::from(LinearImage::from_interleaved(desc, pixels))
        })
        .collect();
    let stack = combine(frames, &StackConfig::light()).unwrap();
    let stacked = stack.image.channel(0);
    let tile = |x0: usize, y0: usize| -> Vec<f64> {
        (0..64 * 64)
            .map(|at| {
                let idx = (y0 + at / 64) * width + x0 + at % 64;
                f64::from(stacked[idx] - sky(0, idx))
            })
            .collect()
    };
    let mean_of = |residuals: &[f64]| residuals.iter().sum::<f64>() / residuals.len() as f64;
    let noise = |x0: usize, y0: usize| {
        let residuals = tile(x0, y0);
        let mean = mean_of(&residuals);
        let square = residuals
            .iter()
            .map(|r| (r - mean) * (r - mean))
            .sum::<f64>();
        (square / residuals.len() as f64).sqrt()
    };
    let middle = noise(224, 160);
    for (x, y) in [(0, 0), (448, 0), (0, 320), (448, 320)] {
        let corner = noise(x, y);
        assert!(corner < 1.1 * middle, "{x} {y}: {corner} against {middle}");
    }
    let corner = tile(0, 0);
    let (trail, clean) = corner.split_at(64);
    let error = 0.001 / (19.0_f64 * 64.0).sqrt();
    assert_close!(mean_of(trail), mean_of(clean), 4.0 * error);
}

/// Frames fitted to the reference as they were stored are taken by those norms, whichever fit is
/// asked for, re-expressed on the least noisy: noises of 1/64, 1/64 and 1/256 at gains 1, 2 and 2
/// make frame 2 the least noisy, so the gains halve, and its offset of 4 leaves each frame's before
/// it is halved: (0 − 4)/2, (6 − 4)/2 and 0. The report counts the frames by what gave their gain.
#[test]
fn frames_fitted_as_they_were_stored_keep_their_norms() {
    let desc = PlanarDesc::new((16, 1), ChannelLayout::Mono);
    let fitted = |gain, offset, source| FrameNorm {
        slots: [SlotNorm::constant(gain, offset)].into_iter().collect(),
        source,
    };
    let mut measured = MeasuredSet::from_images(
        vec![LinearImage::from_interleaved(desc, vec![0.5; 16]); 3],
        Normalization::None,
    );
    let norms = [
        (FrameNorm::identity(1), 1.0 / 64.0),
        (fitted(2.0, 6.0, GainSource::Pixels), 1.0 / 64.0),
        (fitted(2.0, 4.0, GainSource::Assumed), 1.0 / 256.0),
    ];
    for (frame, (norm, sigma)) in measured.set.frames_mut().iter_mut().zip(norms) {
        frame.norm = Some(norm);
        frame.admitted.stats.bg[0] = BgSplit::of_sigma(sigma);
    }
    for kind in [Normalization::Global, Normalization::Multiplicative] {
        let norms = NormFit {
            frames: measured.set.frames(),
            reference: 0,
            slots: measured.slots,
            cancel: &CancelToken::never(),
        }
        .norms(kind)
        .unwrap();
        assert_eq!(
            norms.as_deref().unwrap(),
            [
                fitted(0.5, -2.0, GainSource::Stated),
                fitted(1.0, 1.0, GainSource::Pixels),
                fitted(1.0, 0.0, GainSource::Assumed),
            ],
            "{kind:?}"
        );
        measured.norms = norms;
    }
    let report = Combiner::checked(StackConfig {
        combine: Combine::Mean,
        ..StackConfig::light()
    })
    .unwrap()
    .reduce(&measured)
    .unwrap()
    .report
    .combine;
    assert_eq!(
        (report.pixel_gain_frames, report.assumed_gain_frames),
        (1, 1)
    );
}

/// The gain that carries the dataset's last light onto its first is the ratio its matched stars
/// have, channel by channel: the median over the unsaturated matches of the first frame's aperture
/// flux over the last's, each in its own frame's pixels, 4.2 px about the star, 1.75 of its FWHM,
/// less the median of the ring from 8 to 16 px. The gain of the frames' stars, as a registered run
/// takes it, holds within four of the two medians' combined errors and within 5%; that of their
/// bright pixels, about 700 of the 262 144 it samples of 26 million, within 8%.
#[cfg(feature = "real-data")]
#[test]
fn the_gain_of_real_lights_is_their_stars_flux_ratio() {
    use crate::combine::normalization::star_gain::StarGain;
    use crate::internals::real_data::{LightPair, first_and_last_lights};
    use crate::registration::registrar::Registrar;
    use crate::registration::registration_config::RegistrationConfig;
    use crate::star_detection::centroid::star_photometry::StarPhotometry;
    use crate::star_detection::star_detection_config::StarDetectionConfig;
    use crate::star_detection::star_detector::StarDetector;

    let LightPair { first, last } = first_and_last_lights();
    let mut detector = StarDetector::new(StarDetectionConfig::precise_ground());
    let [reference_stars, target_stars] = [&first, &last].map(|light| detector.detect(light).stars);
    let result = Registrar::new(RegistrationConfig::default())
        .register(&reference_stars, &target_stars)
        .unwrap();
    let warped = StackFrame::registered(&last, WarpConfig::default().warp(&last, result.warp()));
    let norms = MeasuredSet::from_frames(vec![first.clone().into(), warped], Normalization::Global)
        .norms
        .unwrap();
    let [reference, target] =
        [(&first, &reference_stars), (&last, &target_stars)].map(|(light, stars)| {
            let mut widths: Vec<f32> = stars.iter().map(|star| star.fwhm).collect();
            let fwhm = statistics::median_mut(&mut widths);
            StarPhotometry::measure(light, &Admitted::measure(light).stats, stars, fwhm)
        });
    let star_gains = StarGain::of(&reference, &target, &result).unwrap();

    let flux = |image: &LinearImage, channel: usize, at: DVec2| -> Option<f64> {
        let plane = image.channel(channel);
        let USizeVec2 { x, y } = at.round().as_usizevec2();
        if x < 16 || y < 16 || x + 16 >= image.width() || y + 16 >= image.height() {
            return None;
        }
        let (mut core, mut ring) = (Vec::new(), Vec::new());
        for row in y - 16..=y + 16 {
            for col in x - 16..=x + 16 {
                let distance = DVec2::new(col as f64, row as f64).distance(at);
                let value = plane[row * image.width() + col];
                if distance <= 4.2 {
                    core.push(value);
                } else if (8.0..=16.0).contains(&distance) {
                    ring.push(value);
                }
            }
        }
        let sky = f64::from(statistics::median_mut(&mut ring));
        Some(core.iter().map(|&value| f64::from(value) - sky).sum())
    };
    for channel in 0..first.channel_count() {
        let mut ratios: Vec<f32> = result
            .matches()
            .iter()
            .filter_map(|star_match| {
                let reference = &reference_stars[star_match.idxs.reference];
                let target = &target_stars[star_match.idxs.target];
                let measurable = [reference, target]
                    .iter()
                    .all(|star| !star.saturated && star.snr > 20.0);
                let ratio =
                    flux(&first, channel, reference.pos)? / flux(&last, channel, target.pos)?;
                measurable.then_some(ratio as f32)
            })
            .collect();
        assert!(ratios.len() > 50, "{} measurable stars", ratios.len());
        let stars = MedianMad::of_mut(&mut ratios);
        let stars_error = 1.2533 * stars.sigma() / (stars.count as f32).sqrt();
        let measured = star_gains[channel];
        let error = stars_error.libm_hypot(measured.relative_error as f32 * stars.median);
        let held = (4.0 * error).min(0.05 * stars.median);
        assert_close!(measured.gain, stars.median, held, "channel {channel}");
        let pixels = norms[1].slots[channel].gain / norms[0].slots[channel].gain;
        assert_close!(
            pixels,
            stars.median,
            0.08 * stars.median,
            "channel {channel}"
        );
    }
}
