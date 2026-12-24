use std::f64::consts::TAU;

use common::{Buffer2, Libm, USize2, par};
use glam::DVec2;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::measured_set::frame_weights::FrameWeights;
use crate::combine::measured_set::sample_noise::SampleNoise;
use crate::combine::measured_set::{CombineRequest, MeasuredSet};
use crate::combine::normalization::Normalization;
use crate::combine::pixel_coverage::PixelCoverage;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::sigma_clip_config::SigmaClipConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::internals::combine;
use crate::combine::stack_config::trail_growth::TrailGrowth;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stack_config::{DEFAULT_MIN_SURVIVORS, StackConfig};
use crate::combine::stack_frame::StackFrame;
use crate::combine::stack_frame::internals::{stack_frame, with_noise};
use crate::frame::frame_quality::FrameQuality;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::quality_map::QualityMap;
use crate::internals::assertions::assert_close;
use crate::internals::cfa::make_cfa;
use crate::internals::test_rng::TestRng;
use crate::memory::stage::{Stage, Units};
use crate::registration::resample::warp_config::{InterpolationMethod, WarpConfig};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::stack_product::StackProduct;
use crate::stack_product::coverage::Coverage;
use crate::stack_product::quality_planes::QualityPlanes;
use crate::stack_product::weight_plane::WeightKind;

/// A request with the default survivor minimum, no weights and no noise.
fn request(combine: Combine, planes: QualityPlanes) -> CombineRequest<'static> {
    CombineRequest {
        combine,
        weights: None,
        planes,
        min_survivors: DEFAULT_MIN_SURVIVORS,
        noise: None,
    }
}

/// `measured` with every frame measured to have unit noise in every slot, so a sample's variance is
/// one over its confidence.
fn with_unit_noise(mut measured: MeasuredSet) -> MeasuredSet {
    for frame in measured.set.frames_mut() {
        for bg in &mut frame.admitted.stats.bg {
            *bg = BgSplit::of_sigma(1.0);
        }
    }
    measured
}

#[test]
fn unrequested_quality_planes_are_never_allocated() {
    // A plane the request declines is never built by the reducer, which only the combine's own
    // output shows, before `finish_product` shapes it.
    let desc = PlanarDesc::new((4, 2), ChannelLayout::Mono);
    let measured = MeasuredSet::from_images(
        vec![
            LinearImage::from_interleaved(desc, vec![1.0; 8]),
            LinearImage::from_interleaved(desc, vec![3.0; 8]),
        ],
        Normalization::None,
    );
    let combined = |planes| measured.process_chunked(request(Combine::Mean, planes));

    let weight_only = combined(QualityPlanes {
        inverse_variance: false,
        dispersion: false,
        ..QualityPlanes::ALL
    });
    assert!(weight_only.weight.is_some());
    assert!(
        weight_only.inverse_variance.is_none() && weight_only.dispersion.is_none(),
        "a variance or dispersion plane was allocated for a combine that did not ask for one"
    );

    let bare = combined(QualityPlanes::IMAGE_ONLY);
    assert!(bare.weight.is_none());
    assert!(bare.inverse_variance.is_none() && bare.dispersion.is_none());

    // Skipping the planes must not disturb the combined pixels. Two equal-weight samples, 1 and 3,
    // about their mean 2: (1 + 1) / ((2 − 1)·2) = 1.
    let all = combined(QualityPlanes::ALL);
    assert!(
        all.dispersion
            .as_ref()
            .unwrap()
            .channel(0)
            .pixels()
            .iter()
            .all(|&dispersion| dispersion == 1.0)
    );
    assert_eq!(
        bare.pixels.channel(0).pixels(),
        all.pixels.channel(0).pixels()
    );
}

/// The plain weighted mean of `measured` with every plane, under manual `weights` or equal ones.
fn mean_product(measured: &MeasuredSet, weights: Option<&[f32]>) -> StackProduct {
    let weights = weights.map(|weights| FrameWeights::of_frames(weights, measured.slots));
    let noise = SampleNoise::new(measured.normalized());
    let combined = measured.process_chunked(CombineRequest {
        weights: weights.as_ref(),
        noise: Some(&noise),
        ..request(Combine::Mean, QualityPlanes::ALL)
    });
    measured.finish_product(combined, None, None)
}

#[test]
fn the_combine_stage_counts_active_inputs_and_full_outputs() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Rgb);
    let image = || LinearImage::from_interleaved(desc, vec![1.0; 6]);
    let plane = || Buffer2::new((2, 1), vec![1.0; 2]);
    let frames = |flagged: bool| {
        let mut frames = vec![
            StackFrame::from(image()),
            StackFrame::from(image()),
            StackFrame::from(image()),
        ];
        frames[1].quality = FrameQuality::from_coverage(plane());
        frames[2].quality = FrameQuality::from_coverage(plane());
        if flagged {
            frames[0]
                .image
                .set_flags(PixelFlags::from_fn(USize2::new(2, 1), |idx| {
                    if idx == 0 {
                        QualityFlags::SATURATED
                    } else {
                        QualityFlags::default()
                    }
                }));
        }
        MeasuredSet::from_frames(frames, Normalization::None)
    };
    let measured = frames(false);
    // A row of the 2 × 1 output copies `input` bytes a pixel of every frame, into each of the two
    // chunk copies, and the output holds `output` bytes a pixel throughout, beside a combine
    // scratch for the three frames on each worker of the pool, 1301 B (see the drizzle shape's
    // test).
    let scratch = par::threads() * 1301;
    let stage = |input: usize, output: usize| Stage {
        kept_bytes: 0,
        held_bytes: output * 2 + scratch,
        in_flight_bytes: 2 * input * 2,
        units: Units::Rows(1),
    };

    // Inputs: 3 frames × 3 channels, a chunk of each read for every channel, plus the coverage +
    // confidence pair frames 1 and 2 each carry. Residents: 3 channels × (pixels + weight +
    // variance), the coverage plane the gather writes, the dispersion when asked for, and the flag
    // byte a pixel no frame reached would be flagged in.
    assert_eq!(
        measured.combine_stage(Combine::Mean, QualityPlanes::STANDARD),
        stage(13 * 4, 10 * 4 + 1)
    );
    assert_eq!(
        measured.combine_stage(Combine::Mean, QualityPlanes::ALL),
        stage(13 * 4, 13 * 4 + 1)
    );

    // Declining the quality planes drops their residency, so the same frames buy more rows.
    assert_eq!(
        measured.combine_stage(Combine::Mean, QualityPlanes::IMAGE_ONLY),
        stage(13 * 4, 3 * 4 + 1)
    );

    // A clip that knows the image's structure reads a row more either side into each copy, and holds
    // the medians and the units of the one-row band and of those rows: 2 × 3 rows of 2 × 4 B.
    let around = measured.combine_stage(Combine::sigma_clip(3.0), QualityPlanes::IMAGE_ONLY);
    let flat = stage(13 * 4, 3 * 4 + 1);
    assert_eq!(
        around,
        Stage {
            held_bytes: flat.held_bytes + 2 * (2 * 13 * 4 * 2) + 6 * 8,
            ..flat
        }
    );
    // Growing trails take a word a row of each of the three frames, and four masks of one row, whose
    // words come in pairs.
    let growing = Combine::RejectedMean {
        rejection: Rejection::sigma_clip(3.0),
        small_n: None,
        trails: Some(TrailGrowth::DEFAULT),
    };
    assert_eq!(
        measured.combine_stage(growing, QualityPlanes::IMAGE_ONLY),
        Stage {
            held_bytes: around.held_bytes + 3 * 8 + 4 * 16,
            ..around
        }
    );

    // A frame with flags is read a byte a pixel, and the stack's flag plane is the same one byte.
    let flagged = frames(true);
    assert_eq!(
        flagged.combine_stage(Combine::Mean, QualityPlanes::STANDARD),
        stage(13 * 4 + 1, 10 * 4 + 1)
    );

    // A frame whose source declared a null is a mask of its flags: its three channels and the
    // flag byte its mask reads, 3 × 4 + 1, with no quality plane. Three of them give the stack a
    // coverage plane and a flag plane.
    let masked = MeasuredSet::from_frames(
        (0..3)
            .map(|_| {
                let mut image = image();
                image.set_flags(PixelFlags::from_fn(USize2::new(2, 1), |idx| {
                    if idx == 1 {
                        QualityFlags::NO_DATA
                    } else {
                        QualityFlags::default()
                    }
                }));
                StackFrame::from(image)
            })
            .collect(),
        Normalization::None,
    );
    assert_eq!(
        masked.combine_stage(Combine::Mean, QualityPlanes::STANDARD),
        stage(3 * (3 * 4 + 1), 10 * 4 + 1)
    );
}

#[test]
fn finish_product_uniform_equal_weights() {
    // 4 frames, no coverage maps → fast path. Equal weights and unit noise: every pixel sees all 4
    // frames at weight 1, so weight = Σw = 4, inverse variance = (Σw)²/Σw² = 16/4 = 4,
    // coverage = 1.
    let desc = PlanarDesc::new((3, 2), ChannelLayout::Mono);
    let images: Vec<LinearImage> = (0..4)
        .map(|i| LinearImage::from_interleaved(desc, vec![i as f32; 6]))
        .collect();
    let product = mean_product(
        &with_unit_noise(MeasuredSet::from_images(images, Normalization::None)),
        None,
    );
    let inverse_variance = product.inverse_variance.as_ref().unwrap();
    assert!(matches!(
        product.weight.as_ref().unwrap().map,
        QualityMap::Shared(_)
    ));
    assert!(matches!(inverse_variance, QualityMap::Shared(_)));
    assert_eq!(product.image.channel(0).pixels(), &[1.5; 6]);
    // No frame carried a coverage map, so coverage is full and no plane is built — at a
    // full-frame master that is the difference between nothing and 240 MiB.
    let coverage = product.coverage.as_ref().unwrap();
    assert!(
        matches!(coverage, Coverage::Full),
        "fully-covered stack should not materialize a plane: {coverage:?}"
    );
    let weight = product.weight.as_ref().unwrap();
    assert_eq!(weight.kind, WeightKind::Count);
    let QualityMap::Shared(weight) = &weight.map else {
        panic!("a mono stack has one weight plane");
    };
    let QualityMap::Shared(inverse_variance) = inverse_variance else {
        panic!("a mono stack has one inverse variance plane");
    };
    assert_eq!(weight.pixels(), &[4.0; 6]);
    assert_eq!(inverse_variance.pixels(), &[4.0; 6]);
}

#[test]
fn finish_product_full_coverage_frame_weights() {
    // Weights [1,2,3,4] and unit noise, full coverage: weight = 10, Σw² = 1+4+9+16 = 30, inverse
    // variance = 100/30, rounded once.
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let images: Vec<LinearImage> = (0..4)
        .map(|_| LinearImage::from_interleaved(desc, vec![0.5; 2]))
        .collect();
    let product = mean_product(
        &with_unit_noise(MeasuredSet::from_images(images, Normalization::None)),
        Some(&[1.0, 2.0, 3.0, 4.0]),
    );
    let inverse_variance = product.inverse_variance.as_ref().unwrap();
    for p in 0..2 {
        assert_eq!(product.coverage.as_ref().unwrap()[p], 1.0);
        assert_eq!(product.weight.as_ref().unwrap().map.channel(0)[p], 10.0);
        assert_eq!(inverse_variance.channel(0)[p], 100.0 / 30.0);
    }
    assert_eq!(
        product.weight.as_ref().unwrap().kind,
        WeightKind::InverseVariance
    );
}

#[test]
fn finish_product_partial_coverage() {
    // width-3 frames. px1 has support from f0, f1, and f3, while f2 is unsupported. px2 excludes
    // f1 the other way: coverage exactly at the floor, which is border fill rather than data — the
    // two exclusions have to produce the same counts, since one rule decides both.
    // Coverage gates inclusion but does not scale statistical weight. Unit noise:
    //   px0: count 4, Σw = 4, Σw² = 4 → coverage 1.0,  weight 4.0, inverse variance 4
    //   px1: count 3, Σw = 3, Σw² = 3 → coverage 0.75, weight 3.0, inverse variance 3
    //   px2: count 3, as px1
    let desc = PlanarDesc::new((3, 1), ChannelLayout::Mono);
    let cov = [
        [1.0_f32, 1.0, 1.0],
        [1.0, 0.5, PixelCoverage::MIN_CONTRIBUTING],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
    ];
    let frames: Vec<StackFrame> = cov
        .iter()
        .map(|c| {
            let mut frame = StackFrame::from(LinearImage::from_interleaved(desc, vec![0.5; 3]));
            frame.quality = FrameQuality::from_coverage(Buffer2::new((3, 1), c.to_vec()));
            frame
        })
        .collect();
    let measured = with_unit_noise(MeasuredSet::from_frames(frames, Normalization::None));
    let product = mean_product(&measured, None);
    let inverse_variance = product.inverse_variance.as_ref().unwrap();

    assert_eq!(product.coverage.as_ref().unwrap()[0], 1.0);
    assert_eq!(product.weight.as_ref().unwrap().map.channel(0)[0], 4.0);
    assert_eq!(inverse_variance.channel(0)[0], 4.0);

    for pixel in [1, 2] {
        assert_eq!(product.coverage.as_ref().unwrap()[pixel], 0.75, "px{pixel}");
        assert_eq!(
            product.weight.as_ref().unwrap().map.channel(0)[pixel],
            3.0,
            "px{pixel}"
        );
        assert_eq!(inverse_variance.channel(0)[pixel], 3.0, "px{pixel}");
    }
}

/// Light and calibration frames combine through one engine: a resident set of linear frames and
/// one of mono CFA frames give the same median of [1, 3, 2], 2, and the same weighted mean of
/// [10, 20] under [1, 3], 70/4 = 17.5, at every pixel. Neither carries coverage, so the weights
/// reach the reducer unscaled. An RGB set combines per channel: (1 + 5)/2, (2 + 6)/2, (3 + 7)/2.
#[test]
fn light_and_calibration_frames_combine_through_one_engine() {
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
    let sets = |values: &[f32]| {
        let linear = MeasuredSet::from_images(
            values
                .iter()
                .map(|&value| LinearImage::from_interleaved(desc, vec![value; 4]))
                .collect(),
            Normalization::None,
        );
        let mosaic = MeasuredSet::from_images(
            values
                .iter()
                .map(|&value| make_cfa(desc.size(), vec![value; 4], CfaType::Mono))
                .collect(),
            Normalization::None,
        );
        [linear, mosaic]
    };
    for measured in sets(&[1.0, 3.0, 2.0]) {
        assert_eq!(measured.set.tier().combine_budget(), None);
        let median = measured.process_chunked(request(Combine::Median, QualityPlanes::IMAGE_ONLY));
        assert_eq!(median.pixels.channel(0).pixels(), &[2.0; 4]);
    }
    for measured in sets(&[10.0, 20.0]) {
        let weights = FrameWeights::of_frames(&[1.0, 3.0], measured.slots);
        let weighted = measured.process_chunked(CombineRequest {
            weights: Some(&weights),
            ..request(Combine::Mean, QualityPlanes::IMAGE_ONLY)
        });
        assert_eq!(weighted.pixels.channel(0).pixels(), &[17.5; 4]);
    }

    let rgb = |values: [f32; 3]| {
        LinearImage::from_planar_channels(
            PlanarDesc::new((2, 2), ChannelLayout::Rgb),
            values.map(|value| vec![value; 4]),
        )
    };
    let measured = MeasuredSet::from_images(
        vec![rgb([1.0, 2.0, 3.0]), rgb([5.0, 6.0, 7.0])],
        Normalization::None,
    );
    let mean = measured.process_chunked(request(Combine::Mean, QualityPlanes::IMAGE_ONLY));
    for (channel, level) in [3.0, 4.0, 5.0].into_iter().enumerate() {
        assert_eq!(mean.pixels.channel(channel).pixels(), &[level; 4]);
    }
}

#[test]
fn a_frames_null_pixels_are_excluded_from_the_stack_at_those_pixels_alone() {
    // Three 2x2 frames holding 1, 2 and 3 everywhere. Frame 0 declares pixel 1 null, so the mean
    // there is (2 + 3) / 2 = 2.5, and every other pixel is (1 + 2 + 3) / 3 = 2. Normalization is
    // off so the two figures are the plain means.
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
    let frame = |value: f32, null_at: Option<usize>| {
        let mut image = LinearImage::from_interleaved(desc, vec![value; 4]);
        if let Some(idx) = null_at {
            let mut samples = vec![0.0f32; 4];
            samples[idx] = f32::NAN;
            image.set_flags(PixelFlags::of_non_finite(desc.size(), &[&samples]));
        }
        StackFrame::from(image)
    };
    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };

    let stacked = combine(
        vec![frame(1.0, Some(1)), frame(2.0, None), frame(3.0, None)],
        &config,
    )
    .unwrap();

    assert_eq!(stacked.image.channel(0).pixels(), &[2.0, 2.5, 2.0, 2.0]);
    // The reported coverage counts the contributors the value was built from: two of three frames
    // at the masked pixel, all three elsewhere. A frame declaring nulls carries support, which is
    // what makes the plane exist.
    let coverage = stacked
        .coverage
        .as_ref()
        .unwrap()
        .per_pixel()
        .unwrap()
        .channel(0);
    assert_eq!(coverage.pixels(), &[1.0, 2.0 / 3.0, 1.0, 1.0]);
    // Some frame reached every pixel, so the stack flags none.
    assert!(stacked.image.flags().is_none());

    // A pixel every frame declares null is reached by none: 0, with no coverage, and flagged.
    let stacked = combine(
        vec![
            frame(1.0, Some(3)),
            frame(2.0, Some(3)),
            frame(3.0, Some(3)),
        ],
        &config,
    )
    .unwrap();
    assert_eq!(stacked.image.channel(0).pixels(), &[2.0, 2.0, 2.0, 0.0]);
    let coverage = stacked
        .coverage
        .as_ref()
        .unwrap()
        .per_pixel()
        .unwrap()
        .channel(0);
    assert_eq!(coverage.pixels(), &[1.0, 1.0, 1.0, 0.0]);
    let flags = stacked.image.flags().unwrap();
    assert_eq!(
        (0..4).map(|idx| flags.at(idx)).collect::<Vec<_>>(),
        [
            QualityFlags::default(),
            QualityFlags::default(),
            QualityFlags::default(),
            QualityFlags::NO_DATA
        ]
    );

    // A frame null everywhere contributes nowhere, so the stack is the other two throughout —
    // (2 + 3) / 2 = 2.5 — rather than a division by a zero contributor count.
    let mut all_null = LinearImage::from_interleaved(desc, vec![1.0; 4]);
    all_null.set_flags(PixelFlags::of_non_finite(desc.size(), &[&[f32::NAN; 4]]));
    let stacked = combine(
        vec![
            StackFrame::from(all_null),
            frame(2.0, None),
            frame(3.0, None),
        ],
        &config,
    )
    .unwrap();
    assert_eq!(stacked.image.channel(0).pixels(), &[2.5; 4]);
}

/// Coverage decides which frames reach each pixel, and the product's planes count them. Frame A
/// holds 10 and covers both pixels, frame B holds 40 and covers pixel 0 alone, and frame C holds
/// 10 with no quality planes, which is full support. Unit weights and unit noise, mean combine:
///   px0: A, B, C → 60/3 = 20, coverage 3/3, weight 3, inverse variance 3²/(3·1) = 3
///   px1: A, C    → 20/2 = 10, coverage 2/3, weight 2, inverse variance 2²/(2·1) = 2
/// B taken in at px1 would read 20 there. A pixel no frame covers is the warp border's 0.
#[test]
fn coverage_decides_which_frames_reach_each_pixel() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };
    let covered = |value: f32, coverage: [f32; 2]| {
        with_noise(
            stack_frame(
                LinearImage::from_interleaved(desc, vec![value; 2]),
                FrameQuality::from_coverage(Buffer2::new((2, 1), coverage.to_vec())),
            ),
            1.0,
        )
    };
    let product = combine(
        vec![
            covered(10.0, [1.0, 1.0]),
            covered(40.0, [1.0, 0.0]),
            with_noise(
                StackFrame::from(LinearImage::from_interleaved(desc, vec![10.0; 2])),
                1.0,
            ),
        ],
        &config,
    )
    .unwrap();
    assert_eq!(product.image.channel(0).pixels(), &[20.0, 10.0]);
    assert_eq!(
        product
            .coverage
            .as_ref()
            .unwrap()
            .to_plane(0, product.image.desc().size())
            .pixels(),
        &[1.0, 2.0 / 3.0]
    );
    assert_eq!(
        product.weight.as_ref().unwrap().map.channel(0).pixels(),
        &[3.0, 2.0]
    );
    assert_eq!(
        product
            .inverse_variance
            .as_ref()
            .unwrap()
            .channel(0)
            .pixels(),
        &[3.0, 2.0]
    );

    let alone = combine(vec![covered(10.0, [1.0, 0.0])], &config).unwrap();
    assert_eq!(alone.image.channel(0).pixels(), &[10.0, 0.0]);
    assert_eq!(
        alone
            .coverage
            .as_ref()
            .unwrap()
            .to_plane(0, alone.image.desc().size())
            .pixels(),
        &[1.0, 0.0]
    );
    // The uncovered pixel holds no information, not an exact value.
    assert_eq!(
        alone.inverse_variance.as_ref().unwrap().channel(0).pixels(),
        &[1.0, 0.0]
    );
}

/// A flagged sample is left out while `min_survivors` (3) unflagged samples remain at its pixel,
/// and kept otherwise; a saturated one, a lower bound, also stays above the mean of the unflagged.
/// Ten frames, no rejection, the first of them flagged at each pixel:
/// - pixel 0: three saturated at 1, seven clean at 0.25: the bounds stay, (3 + 7 × 0.25)/10 =
///   0.475, and the stack's pixel is flagged;
/// - pixel 1: every frame saturated at 1: all are kept, flagged;
/// - pixel 2: eight saturated at 0.5, two clean at 0.25: two is below three, so all ten stay,
///   (8 × 0.5 + 2 × 0.25)/10 = 0.45, flagged;
/// - pixel 3: four saturated at 1, six clean at 0.9: (4 + 6 × 0.9)/10 = 0.94, flagged;
/// - pixel 4: five saturated at 1, five clean at 2: a bound below what the others measured says
///   nothing, so 2, unflagged; and pixel 5 the same at the clean mean itself, 1;
/// - pixel 6: four saturated defects at 1, six clean at 0.25: a defect bounds nothing, so 0.25,
///   unflagged.
///
/// The report counts the 5 + 5 + 4 left out, and the 3 + 10 + 8 + 4 kept.
#[test]
fn flagged_samples_are_left_out_while_enough_clean_ones_remain() {
    let saturated = QualityFlags::SATURATED;
    let sites = [
        (3, saturated, 1.0, 0.25),
        (10, saturated, 1.0, 0.0),
        (8, saturated, 0.5, 0.25),
        (4, saturated, 1.0, 0.9),
        (5, saturated, 1.0, 2.0),
        (5, saturated, 1.0, 1.0),
        (4, saturated.union(QualityFlags::DEFECT), 1.0, 0.25),
    ];
    let desc = PlanarDesc::new((sites.len(), 1), ChannelLayout::Mono);
    let frames: Vec<StackFrame> = (0..10)
        .map(|frame| {
            let values = sites.map(
                |(count, _, flagged, clean)| {
                    if frame < count { flagged } else { clean }
                },
            );
            let mut image = LinearImage::from_interleaved(desc, values.to_vec());
            image.metadata.derived.set_saturation_flagged(true);
            image.set_flags(PixelFlags::from_fn(desc.size(), |idx| {
                let (count, flags, ..) = sites[idx];
                if frame < count {
                    flags
                } else {
                    QualityFlags::default()
                }
            }));
            image.into()
        })
        .collect();
    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let product = combine(frames, &config).unwrap();
    let pixels = product.image.channel(0).pixels();
    for (&pixel, expected) in pixels.iter().zip([0.475, 1.0, 0.45, 0.94, 2.0, 1.0, 0.25]) {
        assert_close!(pixel, expected, f32::EPSILON);
    }

    assert!(product.image.metadata.derived.saturation_flagged());
    let flags = product.image.flags().unwrap();
    let saturated: Vec<bool> = (0..sites.len())
        .map(|idx| flags.at(idx).intersects(QualityFlags::SATURATED))
        .collect();
    assert_eq!(saturated, [true, true, true, true, false, false, false]);
    assert_eq!(
        product
            .report
            .combine
            .excluded_samples
            .count(QualityFlags::SATURATED),
        14
    );
    assert_eq!(
        product
            .report
            .combine
            .kept_flagged_samples
            .count(QualityFlags::SATURATED),
        25
    );
    assert_eq!(
        product
            .report
            .combine
            .excluded_samples
            .count(QualityFlags::COSMIC_RAY),
        0
    );
}

/// A stack's pixel is flagged for a bound its value is made of, not for one the reduction set aside.
/// Of ten frames, 0.1 ± 0.001 clean and 1 where saturated:
/// - one saturated: the clip cuts it and the median's two middles, the 5th and 6th, are clean;
/// - five: the clip keeps all, and the 6th is a bound, so both are flagged; the median is
///   (0.1 + 1)/2 to the clean ones' scatter;
/// - six: the median's 5th is one too.
#[test]
fn a_bound_the_reduction_sets_aside_flags_nothing() {
    let desc = PlanarDesc::new((1, 1), ChannelLayout::Mono);
    for (method, saturated, value, flagged) in [
        (Combine::sigma_clip(3.0), 1, 0.1, false),
        (Combine::Median, 1, 0.1, false),
        (Combine::Mean, 1, 0.19, true),
        (Combine::Median, 5, 0.55, true),
        (Combine::Median, 6, 1.0, true),
    ] {
        let frames: Vec<StackFrame> = (0..10)
            .map(|frame| {
                let bound = frame < saturated;
                let sign = if frame % 2 == 0 { 1.0 } else { -1.0 };
                let sample = if bound { 1.0 } else { 0.1 + 0.001 * sign };
                let mut image = LinearImage::from_interleaved(desc, vec![sample]);
                image.metadata.derived.set_saturation_flagged(true);
                image.set_flags(PixelFlags::from_fn(desc.size(), |_| {
                    if bound {
                        QualityFlags::SATURATED
                    } else {
                        QualityFlags::default()
                    }
                }));
                image.into()
            })
            .collect();
        let config = StackConfig {
            combine: method,
            weighting: Weighting::Equal,
            normalization: Normalization::None,
            ..StackConfig::light()
        };
        let product = combine(frames, &config).unwrap();
        let context = format!("{method:?} of {saturated}");
        assert_close!(product.image.channel(0)[0], value, 1e-3);
        assert_eq!(
            product
                .image
                .flags()
                .is_some_and(|flags| flags.at(0).intersects(QualityFlags::SATURATED)),
            flagged,
            "{context}"
        );
        if matches!(method, Combine::RejectedMean { .. }) {
            assert_eq!(product.report.combine.rejected_high, 1, "{context}");
        }
    }
}

/// A sample mostly filled from around its pixel, at coverage 0.5, is left out while
/// `min_survivors` (3) well supported ones remain: of five frames, four at 1 and it at 9, the mean
/// is 1. Of three it stays, (1 + 1 + 9)/3 = 11/3. At [`PixelCoverage::WELL_SUPPORTED`] itself it
/// stays among five, (4 + 9)/5 = 2.6. A saturated one above the others' mean leaves all the same,
/// as a guess bounds nothing. The coverage plane counts every sample gathered.
#[test]
fn a_weakly_supported_sample_is_left_out_while_enough_others_remain() {
    let desc = PlanarDesc::new((1, 1), ChannelLayout::Mono);
    let clean = QualityFlags::default();
    for (count, coverage, flags, expected) in [
        (5, 0.5, clean, 1.0),
        (3, 0.5, clean, 11.0 / 3.0),
        (5, PixelCoverage::WELL_SUPPORTED, clean, 2.6),
        (5, 0.5, QualityFlags::SATURATED, 1.0),
    ] {
        let frames: Vec<StackFrame> = (0..count)
            .map(|frame| {
                let (value, coverage, flags) = match frame {
                    0 => (9.0, coverage, flags),
                    _ => (1.0, 1.0, clean),
                };
                let mut image = LinearImage::from_interleaved(desc, vec![value]);
                image.set_flags(PixelFlags::from_fn(desc.size(), |_| flags));
                let mut frame = StackFrame::from(image);
                frame.quality = FrameQuality::from_coverage(Buffer2::new((1, 1), vec![coverage]));
                frame
            })
            .collect();
        let config = StackConfig {
            combine: Combine::Mean,
            weighting: Weighting::Equal,
            normalization: Normalization::None,
            ..StackConfig::light()
        };
        let product = combine(frames, &config).unwrap();
        let what = format!("{count} frames, one at {coverage}, {flags:?}");
        let pixel = product.image.channel(0).pixels()[0];
        assert!(
            (pixel - expected).abs() <= 2.0 * f32::EPSILON,
            "{what}: {pixel}"
        );
        assert_eq!(product.coverage.as_ref().unwrap()[0], 1.0, "{what}");
    }
}

/// The report counts what the rejection took from either end: of ten samples of σ 1, eight within
/// ±1 of 100, the one at −50σ and the one at +50σ; and at a pixel of two high ones, both.
#[test]
fn the_report_counts_the_rejected_samples_of_either_end() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let frames: Vec<StackFrame> = (0..10)
        .map(|frame| {
            let clean = 99.0 + (frame % 5) as f32 * 0.5;
            let values = match frame {
                0 => vec![50.0, 150.0],
                1 => vec![150.0, 150.0],
                _ => vec![clean; 2],
            };
            with_noise(LinearImage::from_interleaved(desc, values).into(), 1.0)
        })
        .collect();
    let config = StackConfig {
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let report = combine(frames, &config).unwrap().report.combine;
    assert_eq!((report.rejected_low, report.rejected_high), (1, 3));
}

/// A clip that knows the image's structure keeps a star's own light. Thirty frames without noise,
/// stated at σ 1, hold one star of 40 000 at a FWHM of 3 px with a σ of 10%, as seeing gives it:
/// on its core and flanks they differ by hundreds of σ. With the structure's share of 1 every sample
/// stays, and the star keeps its flux, 40 000 within a part in a million; with 0 the clip takes
/// samples of it. A hit of 50 on the flat sky, in one frame, is cut either way, alone.
#[test]
fn a_clip_that_knows_structure_keeps_a_stars_own_light() {
    const SIDE: usize = 32;
    let desc = PlanarDesc::new((SIDE, SIDE), ChannelLayout::Mono);
    let stacked = |structure: f32| {
        let mut rng = TestRng::new(0x5EE1);
        let frames = (0..30)
            .map(|frame| {
                let fwhm = 3.0 + 0.3 * f64::from(rng.next_gaussian_f32());
                let variance = (fwhm / 2.354_82) * (fwhm / 2.354_82);
                let mut pixels: Vec<f32> = (0..SIDE * SIDE)
                    .map(|idx| {
                        let (dx, dy) = ((idx % SIDE) as f64 - 15.5, (idx / SIDE) as f64 - 15.5);
                        let light = (-(dx * dx + dy * dy) / (2.0 * variance)).libm_exp();
                        (40_000.0 * light / (TAU * variance)) as f32
                    })
                    .collect();
                if frame == 7 {
                    pixels[2 * SIDE + 3] += 50.0;
                }
                with_noise(LinearImage::from_interleaved(desc, pixels).into(), 1.0)
            })
            .collect();
        let config = StackConfig {
            combine: Combine::rejected(Rejection::SigmaClip(SigmaClipConfig {
                structure,
                ..SigmaClipConfig::DEFAULT
            })),
            weighting: Weighting::Equal,
            normalization: Normalization::None,
            ..StackConfig::light()
        };
        let product = combine(frames, &config).unwrap();
        let pixels = product.image.channel(0).pixels();
        // The star itself is far fainter that far out.
        assert!(pixels[2 * SIDE + 3] < 1e-15, "{structure}: the hit is cut");
        let flux: f64 = pixels.iter().map(|&value| f64::from(value)).sum();
        let report = product.report.combine;
        (flux, report.rejected_low + report.rejected_high)
    };
    let (flux, rejected) = stacked(1.0);
    assert_eq!(rejected, 1);
    assert!((flux / 40_000.0 - 1.0).abs() < 1e-6, "{flux}");
    let (flux, rejected) = stacked(0.0);
    assert!(rejected > 50, "{rejected} {flux}");
    assert!((flux / 40_000.0 - 1.0).abs() > 1e-4, "{flux}");
}

/// A trail takes its faint edges with it, and a star none. Twenty frames of noise of σ 1, one of them
/// crossed by a trail of 20σ and 4 px FWHM: 3 to 5 px from its axis, where it falls from 4.2σ to
/// 0.3σ of the frame, the clip leaves more than 0.1σ of the stack and growth under 0.03. A round
/// blob of 60σ is cut and grows nothing.
#[test]
fn a_trail_takes_its_faint_edges_with_it() {
    const WIDTH: usize = 256;
    const HEIGHT: usize = 160;
    let desc = PlanarDesc::new((WIDTH, HEIGHT), ChannelLayout::Mono);
    // Past the axis of a line a third as high as wide, through the middle.
    let from_axis = |x: usize, y: usize| {
        let (dx, dy) = (x as f64 - 127.5, y as f64 - 79.5);
        (3.0 * dy - dx).abs() / 10.0f64.sqrt()
    };
    let profile = |distance: f64, fwhm: f64| {
        let sigma = fwhm / 2.354_82;
        (-distance * distance / (2.0 * sigma * sigma)).libm_exp()
    };
    let trail = |x: usize, y: usize| 20.0 * profile(from_axis(x, y), 4.0);
    let blob = |x: usize, y: usize| {
        let distance = (x as f64 - 60.0).libm_hypot(y as f64 - 40.0);
        60.0 * profile(distance, 8.0)
    };
    let stacked = |light: &dyn Fn(usize, usize) -> f64, trails: Option<TrailGrowth>| {
        let mut rng = TestRng::new(0x7A11);
        let frames = (0..20)
            .map(|frame| {
                let pixels = (0..WIDTH * HEIGHT)
                    .map(|idx| {
                        let noise = 100.0 + rng.next_gaussian_f32();
                        if frame == 7 {
                            noise + light(idx % WIDTH, idx / WIDTH) as f32
                        } else {
                            noise
                        }
                    })
                    .collect();
                with_noise(LinearImage::from_interleaved(desc, pixels).into(), 1.0)
            })
            .collect();
        let config = StackConfig {
            combine: Combine::RejectedMean {
                rejection: Rejection::sigma_clip(3.0),
                small_n: None,
                trails,
            },
            weighting: Weighting::Equal,
            normalization: Normalization::None,
            ..StackConfig::light()
        };
        combine(frames, &config).unwrap()
    };
    let growth = Some(TrailGrowth::DEFAULT);
    let clean = stacked(&|_, _| 0.0, None);
    // The mean of what the trail leaves in the stack beside it, in the stack's own σ of 1/√20.
    let left = |product: &StackProduct| {
        let (mut sum, mut count) = (0.0, 0.0);
        for (idx, (&with, &without)) in product
            .image
            .channel(0)
            .pixels()
            .iter()
            .zip(clean.image.channel(0).pixels())
            .enumerate()
        {
            if (3.0..=5.0).contains(&from_axis(idx % WIDTH, idx / WIDTH)) {
                sum += f64::from(with) - f64::from(without);
                count += 1.0;
            }
        }
        sum / count * 20.0f64.sqrt()
    };
    let cut = stacked(&trail, None);
    assert!(left(&cut) > 0.1, "{}", left(&cut));
    assert_eq!(cut.report.combine.trail_samples, 0);
    let grown = stacked(&trail, growth);
    assert!(left(&grown).abs() < 0.03, "{}", left(&grown));
    // The trail is 270 px long and 13 wide, less the corners.
    let trail_samples = grown.report.combine.trail_samples;
    assert!((3000..3700).contains(&trail_samples), "{trail_samples}");

    let (cut, grown) = (stacked(&blob, None), stacked(&blob, growth));
    assert!(cut.report.combine.rejected_high > 100);
    assert_eq!(cut.report.combine, grown.report.combine);
    assert_eq!(
        cut.image.channel(0).pixels(),
        grown.image.channel(0).pixels()
    );
}

/// A star core that saturates in every frame of a registered stack keeps its clipped value: the
/// warp carries the bound and its flag rather than leaving the pixel out, the reference keeps its
/// own, and with no clean sample at the core the combine keeps all three. An 8×8 field of 0.25 with
/// a 2×2 core of 1.0 at (3..5, 3..5): the reference as it is, a frame warped by the identity, and
/// one whose source sits a column to the left of the field, warped back by a whole pixel. At whole
/// shifts every tap but the centre weighs exactly zero, so each sample is its source pixel:
/// the core reads (1 + 1 + 1)/3 = 1, flagged, and the pixel beside it 0.25, unflagged.
#[test]
fn a_core_saturated_in_every_frame_keeps_its_clipped_value() {
    let desc = PlanarDesc::new((8, 8), ChannelLayout::Mono);
    let core = |x: usize, y: usize| (3..5).contains(&x) && (3..5).contains(&y);
    let field = |offset: usize| {
        let at = |idx: usize| (idx % 8 + offset, idx / 8);
        let mut image = LinearImage::from_interleaved(
            desc,
            (0..64)
                .map(|idx| {
                    let (x, y) = at(idx);
                    if core(x, y) { 1.0 } else { 0.25 }
                })
                .collect(),
        );
        image.metadata.derived.set_saturation_flagged(true);
        image.set_flags(PixelFlags::from_fn(desc.size(), |idx| {
            let (x, y) = at(idx);
            if core(x, y) {
                QualityFlags::SATURATED
            } else {
                QualityFlags::default()
            }
        }));
        image
    };
    let params = WarpConfig::with_method(InterpolationMethod::Lanczos3);
    let reference = field(0);
    let shifted = field(1);
    let frames = vec![
        stack_frame(
            reference.clone(),
            FrameQuality::for_reference(reference.flag_counts()),
        ),
        StackFrame::registered(
            &reference,
            params.warp(&reference, &WarpTransform::from(Transform::identity())),
        ),
        StackFrame::registered(
            &shifted,
            params.warp(
                &shifted,
                &WarpTransform::from(Transform::translation(DVec2::new(-1.0, 0.0))),
            ),
        ),
    ];
    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let product = combine(frames, &config).unwrap();
    let pixels = product.image.channel(0).pixels();
    let flags = product.image.flags().unwrap();
    assert_eq!(pixels[3 * 8 + 3], 1.0);
    assert_eq!(flags.at(3 * 8 + 3), QualityFlags::SATURATED);
    assert_eq!(pixels[3 * 8 + 5], 0.25);
    assert_eq!(flags.at(3 * 8 + 5), QualityFlags::default());
}

/// A uniform −0.7 survives the warp and the weighted combine at every interpolation method. The
/// warp sums up to 64 weighted taps in f32, each addition rounding by at most half an ulp of 0.7
/// (3e-8): under 2e-6 in the warped frame, half that in its mean with the unwarped one.
#[test]
fn signed_uniform_warp_and_weighted_combine_preserve_dc() {
    let desc = PlanarDesc::new((24, 20), ChannelLayout::Mono);
    let expected = -0.7;
    let source = LinearImage::from_interleaved(desc, vec![expected; desc.pixel_count()]);
    let transform = WarpTransform::from(Transform::translation(DVec2::new(-2.37, 1.43)));
    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };

    for method in InterpolationMethod::ALL {
        let warped = WarpConfig::with_method(method).warp(&source, &transform);
        let frames = vec![
            StackFrame::from(source.clone()),
            StackFrame::registered(&source, warped),
        ];
        let product = combine(frames, &config.clone()).unwrap();
        for (pixel, &actual) in product.image.channel(0).pixels().iter().enumerate() {
            assert_close!(actual, expected, 1e-6, "{method:?} pixel {pixel}");
        }
    }
}

#[test]
fn requested_planes_decide_what_the_combine_allocates() {
    // Every ancillary plane is a full image-sized allocation the reducer writes per pixel, so
    // "not requested" must mean "never built".
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let frames = || {
        (0..6)
            .map(|i| {
                StackFrame::from(LinearImage::from_interleaved(
                    desc,
                    vec![i as f32, i as f32],
                ))
            })
            .collect::<Vec<_>>()
    };
    let stack = |config: StackConfig| combine(frames(), &config).unwrap();

    // A mean asked for everything gets everything.
    let all = stack(StackConfig {
        combine: Combine::Mean,
        quality: QualityPlanes::ALL,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    });
    assert!(all.coverage.is_some());
    assert!(all.weight.is_some());
    assert!(all.inverse_variance.is_some());
    assert!(all.dispersion.is_some());

    // The default asks for the standard planes, which leave out the dispersion.
    let standard = stack(StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    });
    assert!(standard.inverse_variance.is_some() && standard.dispersion.is_none());

    // A median is not a linear combination, so its variance plane is absent even when requested,
    // and never allocated. It weighs no frame, so its weight is a count.
    let median = stack(StackConfig {
        combine: Combine::Median,
        quality: QualityPlanes::ALL,
        weighting: Weighting::Noise,
        normalization: Normalization::None,
        ..StackConfig::light()
    });
    assert!(median.coverage.is_some());
    assert_eq!(
        median.weight.as_ref().map(|weight| weight.kind),
        Some(WeightKind::Count),
        "a median still reports weight"
    );
    assert!(
        median.inverse_variance.is_none() && median.dispersion.is_none(),
        "a median has no linear-combine variance factor and no dispersion"
    );

    // Image only: no ancillary plane survives, whatever the method would support.
    let bare = stack(StackConfig {
        combine: Combine::Mean,
        quality: QualityPlanes::IMAGE_ONLY,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    });
    assert!(bare.coverage.is_none());
    assert!(bare.weight.is_none());
    assert!(bare.inverse_variance.is_none() && bare.dispersion.is_none());
    // The combined pixels are unaffected by which planes were asked for.
    assert_eq!(
        bare.image.channel(0).pixels(),
        all.image.channel(0).pixels()
    );
}
