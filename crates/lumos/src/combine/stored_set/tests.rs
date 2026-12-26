use std::panic;
use std::sync::Arc;

use common::{Buffer2, CancelToken, TempDir, USize2, par};
use imaginarium::{ChannelLayout, PlanarDesc, RasterFormat};

use crate::combine::error::StackError;
use crate::combine::normalization::Normalization;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::test_internals::combine;
use crate::combine::stack_config::trail_growth::TrailGrowth;
use crate::combine::stack_frame::StackFrame;
use crate::combine::stack_frame::test_internals::stack_frame;
use crate::combine::stored_set::StoredSet;
use crate::frame::admitted::Admitted;
use crate::frame::frame_plane::FramePlane;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::run_scratch::RunScratch;
use crate::frame_store::storage_tier::{CombineBudget, StorageTier};
use crate::frame_store::stored_frame::{FrameWrite, SetKind, StoredFrame};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::error::FrameDescMismatch;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::FlatGain;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::image_provenance::{
    ColorProvenance, DemosaicProvenance, ImageProvenance, RasterTransfer, RowOrder,
    SourceProvenance,
};
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::ingest::error::AdmissionError;
use crate::ingest::frame_check::FrameCheck;
use crate::ingest::set_facts::SetFacts;
use crate::internals::assertions::bits;
use crate::internals::cfa::make_cfa;
use crate::memory::budget::Budget;
use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
use crate::memory::run_plan::RunPlan;
use crate::progress::progress_callback::ProgressCallback;
use crate::progress::progress_monitor::ProgressMonitor;
use common::Rng;

/// `frames` as an earlier stage stored them in RAM, the first the reference.
fn of_stage(frames: Vec<StoredFrame>) -> Result<StoredSet, StackError> {
    StoredSet::of_stage(
        frames,
        0,
        StorageTier::UNPLANNED,
        ProgressMonitor::unattended(),
    )
}

/// Every frame of `frames` through the per-frame checks, in order.
fn validate_frames(frames: &[StoredFrame], desc: PlanarDesc) -> Result<(), StackError> {
    SetFacts::check_set(frames.iter().map(|frame| &frame.admitted.facts))?;
    for (idx, frame) in frames.iter().enumerate() {
        FrameCheck {
            idx,
            cancel: &CancelToken::never(),
        }
        .stored(frame, desc)?;
    }
    Ok(())
}

/// The per-frame geometry check names the frame and the plane. It guards every stored plane a
/// caller hands in; the pipeline's own frames hold it as a contract, asserted in debug builds.
#[test]
fn stored_frames_of_the_wrong_shape_are_rejected_not_sliced() {
    // A stored plane is sliced to the set's pixel count, so a mismatched frame would fault out of
    // a slice index naming neither the frame nor the field; the geometry check runs first and names
    // both.
    let desc = PlanarDesc::new((4, 2), ChannelLayout::Mono);
    let frame = |pixels: usize| {
        let image = LinearImage::from_interleaved(
            PlanarDesc::new((pixels, 1), ChannelLayout::Mono),
            vec![1.0; pixels],
        );
        let stats = Admitted::measure(&image);
        StoredFrame::from_memory(image, FrameQuality::None, stats)
    };

    // Short channel plane: 4 samples where the set wants 8.
    let error = validate_frames(&[frame(8), frame(4)], desc).unwrap_err();
    assert!(
        matches!(
            error,
            StackError::Admission(AdmissionError::StoredFramePlaneSamples {
                idx: 1,
                plane: FramePlane::Channel,
                expected: 8,
                actual: 4,
            })
        ),
        "expected a geometry error naming frame 1, got {error:?}"
    );

    // A mono frame of a color set's pixel count lacks two of its channels.
    let color = PlanarDesc::new((4, 2), ChannelLayout::Rgb);
    let error = validate_frames(&[frame(8)], color).unwrap_err();
    assert!(
        matches!(
            error,
            StackError::Admission(AdmissionError::StoredFrameChannels {
                idx: 0,
                expected: 3,
                actual: 1,
            })
        ),
        "{error:?}"
    );

    // A quality plane of the wrong length is caught the same way.
    let image = LinearImage::from_interleaved(desc, vec![1.0; 8]);
    let stats = Admitted::measure(&image);
    let short_coverage = StoredFrame::from_memory(
        image,
        FrameQuality::from_coverage(Buffer2::new((2, 1), vec![1.0; 2])),
        stats,
    );
    let error = validate_frames(&[short_coverage], desc).unwrap_err();
    assert!(
        matches!(
            error,
            StackError::Admission(AdmissionError::StoredFramePlaneSamples {
                plane: FramePlane::Coverage,
                expected: 8,
                actual: 2,
                ..
            })
        ),
        "expected a coverage geometry error, got {error:?}"
    );

    // A correctly shaped set passes, and builds.
    assert!(validate_frames(&[frame(8), frame(8)], desc).is_ok());
    assert!(of_stage(vec![frame(8), frame(8)]).is_ok());
}

/// A pipeline frame that breaks the promised geometry is reported at the set in debug builds: a
/// frame of 4 pixels after one of 8.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "stored frame 1 breaks the pipeline's own frame contract")]
fn a_stored_frame_of_the_wrong_shape_is_a_pipeline_bug() {
    let frame = |height: usize| {
        let desc = PlanarDesc::new((4, height), ChannelLayout::Mono);
        let image = LinearImage::from_interleaved(desc, vec![1.0; desc.pixel_count()]);
        let admitted = Admitted::measure(&image);
        StoredFrame::from_memory(image, FrameQuality::None, admitted)
    };
    let _set = of_stage(vec![frame(2), frame(1)]);
}

/// The product takes the metadata of the frame named as the reference: exposures of 10, 20 and
/// 30 s, so the figure names the frame. A set must hold its reference.
#[test]
fn the_reference_gives_the_set_its_metadata() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let set = |reference: usize| {
        let frames = [10.0, 20.0, 30.0]
            .map(|exposure| {
                let mut image = LinearImage::from_interleaved(desc, vec![1.0; 2]);
                image.metadata.header.exposure_time = Some(exposure);
                let admitted = Admitted::measure(&image);
                StoredFrame::from_memory(image, FrameQuality::None, admitted)
            })
            .into_iter()
            .collect();
        StoredSet::of_stage(
            frames,
            reference,
            StorageTier::UNPLANNED,
            ProgressMonitor::unattended(),
        )
        .unwrap()
    };
    for (reference, exposure) in [(0, 10.0), (2, 30.0)] {
        assert_eq!(
            set(reference).metadata().header.exposure_time,
            Some(exposure)
        );
    }
    assert!(panic::catch_unwind(|| set(3)).is_err());
}

/// A stack is computed in the domain of its reference, and states it, or in the first a frame
/// declares where the reference declares none. Two frames of 1.0, at 1 and at 2 of the source's a
/// unit: in the second's domain the first is 0.5, and their mean 0.75; in the first's the second is
/// 2, and their mean 1.5.
#[test]
fn a_stack_is_in_the_domain_of_its_reference() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let stacked = |scales: [Option<f64>; 2], reference: usize| {
        let frames = scales
            .map(|scale| {
                let mut image = LinearImage::from_interleaved(desc, vec![1.0; 2]);
                image
                    .metadata
                    .derived
                    .set_domain(scale.map(|scale| SampleDomain {
                        scale,
                        origin: ScaleOrigin::Declared,
                        pedestal: Pedestal::Removed,
                        unit: None,
                    }));
                let admitted = Admitted::measure(&image);
                StoredFrame::from_memory(image, FrameQuality::None, admitted)
            })
            .into_iter()
            .collect();
        let tier = StorageTier::UNPLANNED;
        let set =
            StoredSet::of_stage(frames, reference, tier, ProgressMonitor::unattended()).unwrap();
        let combiner = StackConfig::plain(Combine::Mean).begin(2).unwrap();
        let image = combiner.combine(set).unwrap().product.image;
        let scale = image.metadata.derived.domain().map(|domain| domain.scale);
        (image.channel(0)[0], scale)
    };
    let both = [Some(1.0), Some(2.0)];
    assert_eq!(stacked(both, 0), (1.5, Some(1.0)));
    assert_eq!(stacked(both, 1), (0.75, Some(2.0)));
    assert_eq!(stacked([None, Some(2.0)], 0), (1.0, Some(2.0)));
    assert_eq!(stacked([None, None], 0), (1.0, None));
}

/// The rows a chunk reads stop at the image's.
#[test]
fn a_chunk_reads_the_rows_beside_its_own() {
    let desc = PlanarDesc::new((1, 150), ChannelLayout::Mono);
    let image = LinearImage::from_interleaved(desc, vec![1.0; 150]);
    let set = StoredSet::of_images(vec![image.into()], ProgressMonitor::unattended()).unwrap();
    for (rows, beside, read) in [
        (0..64, 1, 0..65),
        (64..128, 1, 63..129),
        (128..150, 1, 127..150),
        (64..128, 0, 64..128),
    ] {
        assert_eq!(set.read_rows(&rows, beside), read);
    }
}

/// Every frame must carry the first frame's mosaic pattern, or, like it, none: the same pixel is a
/// different color under another pattern, and a demosaiced frame is no mosaic at all.
#[test]
fn stored_frames_must_share_one_cfa_pattern() {
    let size = USize2::new(4, 2);
    let desc = PlanarDesc::new(size, ChannelLayout::Mono);
    let mosaic = |cfa_type: CfaType| {
        let image = make_cfa(size, vec![1.0; size.pixel_count()], cfa_type);
        let stats = Admitted::measure(&image);
        StoredFrame::from_memory(image, FrameQuality::None, stats)
    };
    let linear = || {
        let image = LinearImage::from_interleaved(desc, vec![1.0; size.pixel_count()]);
        let stats = Admitted::measure(&image);
        StoredFrame::from_memory(image, FrameQuality::None, stats)
    };
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let bggr = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr));

    for (frames, actual, expected) in [
        (vec![mosaic(rggb), mosaic(bggr)], Some(bggr), Some(rggb)),
        (vec![mosaic(rggb), linear()], None, Some(rggb)),
        (
            vec![linear(), mosaic(CfaType::Mono)],
            Some(CfaType::Mono),
            None,
        ),
    ] {
        let error = of_stage(frames).unwrap_err();
        assert!(
            matches!(
                error,
                StackError::Admission(AdmissionError::CfaPatternMismatch {
                    idx: 1,
                    actual: a,
                    reference_idx: 0,
                    expected: e,
                }) if a == actual && e == expected
            ),
            "{error:?}"
        );
    }
    assert!(of_stage(vec![mosaic(rggb), mosaic(rggb)]).is_ok());
    assert!(of_stage(vec![linear(), linear()]).is_ok());
}

/// Stored frames are held to the same pairing as caller-supplied ones
/// (`stack_images_rejects_warp_quality_planes_that_disagree_about_support`): coverage and
/// confidence must agree on which pixels a frame reaches, and neither is ever negative.
#[test]
fn stored_frames_with_planes_that_disagree_about_support_are_rejected() {
    let desc = PlanarDesc::new((4, 1), ChannelLayout::Mono);
    let frame = |coverage: [f32; 4], confidence: [f32; 4]| {
        let image = LinearImage::from_interleaved(desc, vec![1.0; 4]);
        let stats = Admitted::measure(&image);
        let quality = FrameQuality::Planes {
            coverage: Buffer2::new((4, 1), coverage.to_vec()),
            confidence: Buffer2::new((4, 1), confidence.to_vec()),
        };
        StoredFrame::from_memory(image, quality, stats)
    };
    let refused = |frame| validate_frames(&[frame], desc).unwrap_err();

    let error = refused(frame([1.0; 4], [1.0, 1.0, 0.0, 1.0]));
    assert!(
        matches!(
            error,
            StackError::Admission(AdmissionError::FrameQualityPairMismatch {
                idx: 0,
                pixel: 2,
                coverage: 1.0,
                confidence: 0.0,
            })
        ),
        "expected a pair mismatch at pixel 2, got {error:?}"
    );
    let error = refused(frame([1.0, -0.5, 1.0, 1.0], [1.0; 4]));
    assert!(
        matches!(
            error,
            StackError::Admission(AdmissionError::InvalidQualityPlaneValue {
                idx: 0,
                plane: FramePlane::Coverage,
                pixel: 1,
                value: -0.5,
            })
        ),
        "expected a negative coverage at pixel 1, got {error:?}"
    );

    // The pair the warp would have produced there builds.
    let pair = [1.0, 1.0, 0.0, 1.0];
    assert!(of_stage(vec![frame(pair, pair)]).is_ok());
}

/// A frame's plane reads the rows asked for, resident or memory-mapped alike: row 1 of a 4 × 3
/// ramp is pixels 4..8, and the whole plane is the ramp. A spilled set budgets its chunks against the
/// run's budget, here one no frame fits.
#[test]
fn stored_planes_read_their_rows_in_memory_and_on_disk() {
    let temp_dir = TempDir::new("lumos_read_chunk_disk_test");
    let scratch = RunScratch::create(temp_dir.path()).unwrap();
    let desc = PlanarDesc::new((4, 3), ChannelLayout::Mono);
    let ramp: Vec<f32> = (0..12).map(|i| i as f32).collect();
    let image = LinearImage::from_interleaved(desc, ramp.clone());

    let resident = StoredSet::from_images(vec![image.clone()]);
    let budget = Budget::new(10, 1);
    let frame = MemoryStage {
        kept_bytes: 48,
        held_bytes: 0,
        in_flight_bytes: 0,
        units: Units::Frames,
        set: FrameSet::Stored,
    };
    let spilled = StoredSet::of_stage(
        vec![
            FrameWrite {
                image: &image,
                quality: FrameQuality::None,
                set: SetKind::Unwarped,
                admitted: Admitted::measure(&image),
            }
            .write(&scratch)
            .unwrap(),
        ],
        0,
        StorageTier::for_plan(&RunPlan::of(1, 0, &[frame], budget), temp_dir.path()).unwrap(),
        ProgressMonitor::unattended(),
    )
    .unwrap();
    // The plan expects the one 48-byte frame in work, spilled, at its peak, 38 past the budget.
    let StorageTier::Spilled { combine, .. } = spilled.tier() else {
        panic!("the frame does not fit");
    };
    assert_eq!(
        *combine,
        CombineBudget {
            other_overcommit: 38,
            planned_peak_bytes: Some(48),
            ..CombineBudget::new(budget)
        }
    );
    for set in [&resident, &spilled] {
        let plane = &set.frames()[0].image.channels[0];
        assert_eq!(plane.chunk(4..8), &ramp[4..8]);
        assert_eq!(plane.chunk(0..12), ramp.as_slice());
    }
}

#[test]
fn stack_images_rejects_frames_whose_rows_run_from_opposite_ends() {
    // Rows are decoded in the order the file stored them, so a BOTTOM-UP frame and a TOP-DOWN one
    // of the same field are upside-down relative to each other, which registration cannot
    // reconcile; the cause is named here.
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
    let frame = |row_order: Option<RowOrder>| {
        let mut image = LinearImage::from_interleaved(desc, vec![1.0; 4]);
        image.metadata.derived.set_provenance(Some(ImageProvenance {
            source: SourceProvenance::Raster {
                format: RasterFormat::Tiff,
                transfer: RasterTransfer::Float,
            },
            color: ColorProvenance::Monochrome,
            clipped: false,
            demosaic: DemosaicProvenance::None,
            row_order,
        }));
        StackFrame::from(image)
    };
    let stack = |orders: [Option<RowOrder>; 2]| {
        combine(
            orders.map(frame).into_iter().collect(),
            &StackConfig::plain(StackConfig::light().combine),
        )
    };

    assert!(
        matches!(
            stack([Some(RowOrder::TopDown), Some(RowOrder::BottomUp)]).unwrap_err(),
            StackError::Admission(AdmissionError::RowOrderMismatch {
                idx: 1,
                reference_idx: 0,
                ..
            })
        ),
        "a mirrored frame must be named, not averaged in"
    );

    // Agreeing on either order stacks, and so does a set where a frame declares none: an
    // undeclared order is "cannot tell", not a rejection.
    for orders in [
        [Some(RowOrder::TopDown), Some(RowOrder::TopDown)],
        [Some(RowOrder::BottomUp), Some(RowOrder::BottomUp)],
        [Some(RowOrder::BottomUp), None],
        [None, None],
    ] {
        assert!(stack(orders).is_ok(), "orders {orders:?} must stack");
    }
}

#[test]
fn stack_images_rejects_frames_decoded_into_different_sample_domains() {
    type Declared<'a> = Option<(f64, ScaleOrigin, Option<&'a str>)>;

    // A `uint16` FITS is divided by 65535, a `float32` one holding the same ADU by 1.
    // `Normalization::Global` would absorb the 65535× into its fitted
    // gain and hand back a plausible-looking stack. FITS files from anyone but lumos record no
    // pedestal.
    let domain = |scale: f64, origin: ScaleOrigin, unit: Option<&str>| SampleDomain {
        scale,
        origin,
        pedestal: Pedestal::Unknown,
        unit: unit.map(str::to_owned),
    };
    let frame = |declared: Declared<'_>| {
        let mut image = LinearImage::from_interleaved(
            PlanarDesc::new((2, 2), ChannelLayout::Mono),
            vec![1.0; 4],
        );
        image
            .metadata
            .derived
            .set_domain(declared.map(|(scale, origin, unit)| domain(scale, origin, unit)));
        image
    };
    let stack = |frames: [Declared<'_>; 2]| {
        combine(
            frames
                .map(|declared| frame(declared).into())
                .into_iter()
                .collect(),
            &StackConfig::plain(StackConfig::light().combine),
        )
    };

    assert!(
        matches!(
            stack([
                Some((65_535.0, ScaleOrigin::Declared, None)),
                Some((1.0, ScaleOrigin::Assumed, None)),
            ])
            .unwrap_err(),
            StackError::Admission(AdmissionError::SampleDomainMismatch {
                idx: 1,
                reference_idx: 0,
                ..
            })
        ),
        "a declared span against an assumed one must be named, not absorbed into the fitted gain"
    );

    // Two declared spans in one unit convert exactly: frame 1 reads 1.0 on twice frame 0's span,
    // so it is worth 2.0 of frame 0's units and the mean is 1.5.
    let converted = stack([
        Some((1.0, ScaleOrigin::Declared, None)),
        Some((2.0, ScaleOrigin::Declared, None)),
    ])
    .unwrap();
    assert_eq!(converted.image.channel(0).pixels(), &[1.5; 4]);

    // Known pedestals convert by an offset. Frame 0 keeps 0.5 on unit scale and frame 1 has none,
    // so frame 1's 1.0 is 1.0 + 0.5 = 1.5 in frame 0's domain and the mean is 1.25.
    let pedestal_frame = |pedestal| {
        let mut image = LinearImage::from_interleaved(
            PlanarDesc::new((2, 2), ChannelLayout::Mono),
            vec![1.0; 4],
        );
        image.metadata.derived.set_domain(Some(SampleDomain {
            pedestal,
            ..domain(1.0, ScaleOrigin::Declared, None)
        }));
        image
    };
    let offset = combine(
        vec![
            pedestal_frame(Pedestal::Kept(0.5)).into(),
            pedestal_frame(Pedestal::Removed).into(),
        ],
        &StackConfig::plain(StackConfig::light().combine),
    )
    .unwrap();
    assert_eq!(offset.image.channel(0).pixels(), &[1.25; 4]);

    // The same rejection with no span to give it away: one span, two quantities. Without BUNIT
    // a surface brightness would be averaged with a count rate.
    assert!(
        matches!(
            stack([
                Some((1.0, ScaleOrigin::Declared, Some("Jy/beam"))),
                Some((1.0, ScaleOrigin::Declared, Some("count/s"))),
            ])
            .unwrap_err(),
            StackError::Admission(AdmissionError::SampleDomainMismatch {
                idx: 1,
                reference_idx: 0,
                ..
            })
        ),
        "two units on one span must be named"
    );

    // A frame that states no unit cannot vouch for the ones that do, so the reference is the
    // first frame to state one, frame 1 here. Comparing every frame against frame 0 alone would
    // let this set through on frame order.
    assert!(
        matches!(
            combine(
                [
                    Some((1.0, ScaleOrigin::Declared, None)),
                    Some((1.0, ScaleOrigin::Declared, Some("Jy/beam"))),
                    Some((1.0, ScaleOrigin::Declared, Some("count/s"))),
                ]
                .map(|declared| frame(declared).into())
                .into_iter()
                .collect(),
                &StackConfig::plain(StackConfig::light().combine)
            )
            .unwrap_err(),
            StackError::Admission(AdmissionError::SampleDomainMismatch {
                idx: 2,
                reference_idx: 1,
                ..
            })
        ),
        "a unitless first frame must not vouch for two frames that disagree with each other"
    );

    // An assumed scale of 1 relates to a declared one of 1, and that to a declared 65535, but the
    // two ends do not relate: refused in every order, and admitted without the assumed frame.
    let scales = [
        Some((1.0, ScaleOrigin::Declared, None)),
        Some((1.0, ScaleOrigin::Assumed, None)),
        Some((65_535.0, ScaleOrigin::Declared, None)),
    ];
    for [a, b, c] in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let result = combine(
            [a, b, c]
                .map(|at: usize| frame(scales[at]).into())
                .into_iter()
                .collect(),
            &StackConfig::plain(StackConfig::light().combine),
        );
        assert!(
            matches!(
                result,
                Err(StackError::Admission(
                    AdmissionError::SampleDomainMismatch { .. }
                ))
            ),
            "{a} {b} {c}"
        );
    }
    assert!(stack([scales[0], scales[2]]).is_ok());

    // Matching domains stack, and so does a set where a frame declares none: "cannot tell" is not
    // a rejection.
    let declared = ScaleOrigin::Declared;
    let assumed = ScaleOrigin::Assumed;
    for domains in [
        [
            Some((65_535.0, declared, None)),
            Some((65_535.0, declared, None)),
        ],
        [Some((65_535.0, declared, None)), None],
        [None, None],
        [
            Some((1.0, declared, Some("ADU"))),
            Some((1.0, declared, Some("ADU"))),
        ],
        [
            Some((1.0, declared, Some("ADU"))),
            Some((1.0, declared, None)),
        ],
        [Some((1.0, assumed, None)), Some((1.0, assumed, None))],
    ] {
        assert!(stack(domains).is_ok(), "domains {domains:?} must stack");
    }
}

#[test]
fn stack_images_size_errors() {
    let a =
        LinearImage::from_interleaved(PlanarDesc::new((4, 4), ChannelLayout::Mono), vec![1.0; 16]);
    let b =
        LinearImage::from_interleaved(PlanarDesc::new((2, 2), ChannelLayout::Mono), vec![1.0; 4]);
    let result = combine(
        vec![a.into(), b.into()],
        &StackConfig::plain(StackConfig::light().combine),
    );
    assert!(matches!(
        result.unwrap_err(),
        StackError::Admission(AdmissionError::FrameDesc(FrameDescMismatch { idx: 1, .. }))
    ));

    // Either plane of the pair is named for itself; the wrong-shaped one is the one reported.
    for (expected_plane, coverage, confidence) in [
        (
            FramePlane::Coverage,
            Buffer2::new_filled((2, 2), 1.0),
            Buffer2::new_filled((4, 4), 1.0),
        ),
        (
            FramePlane::Confidence,
            Buffer2::new_filled((4, 4), 1.0),
            Buffer2::new_filled((2, 2), 1.0),
        ),
    ] {
        let frame = stack_frame(
            LinearImage::from_interleaved(
                PlanarDesc::new((4, 4), ChannelLayout::Mono),
                vec![1.0; 16],
            ),
            FrameQuality::Planes {
                coverage,
                confidence,
            },
        );
        let error = combine(
            vec![frame],
            &StackConfig::plain(StackConfig::light().combine),
        )
        .unwrap_err();
        assert!(
            matches!(
                error,
                StackError::PlaneSizeMismatch {
                    idx: 0,
                    plane,
                    expected: USize2 { width: 4, height: 4 },
                    actual: USize2 { width: 2, height: 2 },
                } if plane == expected_plane
            ),
            "expected a {expected_plane} size error, got {error:?}"
        );
    }
}

#[test]
fn stack_images_rejects_invalid_warp_quality_values() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    // Each plane carries its own range — coverage a fraction, confidence any non-negative weight —
    // so the out-of-range value is paired with an in-range partner to isolate it.
    for (coverage, confidence, expected_plane, expected_value) in [
        (
            Buffer2::new((2, 1), vec![1.0, 1.1]),
            Buffer2::new((2, 1), vec![1.0, 1.0]),
            FramePlane::Coverage,
            1.1,
        ),
        (
            Buffer2::new((2, 1), vec![1.0, 1.0]),
            Buffer2::new((2, 1), vec![1.0, -0.1]),
            FramePlane::Confidence,
            -0.1,
        ),
    ] {
        let error = combine(
            vec![stack_frame(
                LinearImage::from_interleaved(desc, vec![1.0; 2]),
                FrameQuality::Planes {
                    coverage,
                    confidence,
                },
            )],
            &StackConfig::plain(StackConfig::light().combine),
        )
        .unwrap_err();
        assert!(
            matches!(
                error,
                StackError::Admission(AdmissionError::InvalidQualityPlaneValue {
                    idx: 0,
                    plane,
                    pixel: 1,
                    value,
                }) if plane == expected_plane && value == expected_value
            ),
            "expected an out-of-range {expected_plane} value, got {error:?}"
        );
    }
}

/// Both halves of the pairing the combine leans on: a covered pixel at zero confidence would enter
/// the statistics weightless, and a confident pixel at zero coverage would be dropped despite
/// having data. Neither is a shape a warp produces, so both are rejected rather than combined.
#[test]
fn stack_images_rejects_warp_quality_planes_that_disagree_about_support() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    for (coverage, confidence) in [
        (vec![1.0, 1.0], vec![1.0, 0.0]),
        (vec![1.0, 0.0], vec![1.0, 0.5]),
    ] {
        let expected_coverage = coverage[1];
        let expected_confidence = confidence[1];
        let error = combine(
            vec![stack_frame(
                LinearImage::from_interleaved(desc, vec![1.0; 2]),
                FrameQuality::Planes {
                    coverage: Buffer2::new((2, 1), coverage),
                    confidence: Buffer2::new((2, 1), confidence),
                },
            )],
            &StackConfig::plain(StackConfig::light().combine),
        )
        .unwrap_err();
        assert!(
            matches!(
                error,
                StackError::Admission(AdmissionError::FrameQualityPairMismatch {
                    idx: 0,
                    pixel: 1,
                    coverage,
                    confidence,
                }) if coverage == expected_coverage && confidence == expected_confidence
            ),
            "expected a pair mismatch at pixel 1, got {error:?}"
        );
    }

    // The matched pair the same planes describe still combines.
    let product = combine(
        vec![stack_frame(
            LinearImage::from_interleaved(desc, vec![1.0; 2]),
            FrameQuality::Planes {
                coverage: Buffer2::new((2, 1), vec![1.0, 0.0]),
                confidence: Buffer2::new((2, 1), vec![1.0, 0.0]),
            },
        )],
        &StackConfig::plain(Combine::Mean),
    )
    .unwrap();
    assert_eq!(product.image.channel(0).pixels(), &[1.0, 0.0]);
}

#[test]
fn stack_images_rejects_each_nonfinite_sample_class_with_location() {
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Rgb);
    let finite =
        LinearImage::from_planar_channels(desc, [vec![1.0; 4], vec![1.0; 4], vec![1.0; 4]]);

    for invalid_value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let invalid = LinearImage::from_planar_channels(
            desc,
            [
                vec![1.0; 4],
                vec![2.0, 2.0, invalid_value, 2.0],
                vec![3.0; 4],
            ],
        );
        let error = combine(
            vec![finite.clone().into(), invalid.into()],
            &StackConfig::plain(Combine::Mean),
        )
        .unwrap_err();

        let StackError::Admission(AdmissionError::NonFiniteImageSample {
            idx,
            channel,
            pixel,
            value,
        }) = error
        else {
            panic!("expected a non-finite image sample error, got {error:?}");
        };
        assert_eq!(idx, 1);
        assert_eq!(channel, 1);
        assert_eq!(pixel, 2);
        assert_eq!(value.to_bits(), invalid_value.to_bits());
    }
}

#[test]
fn cancelled_stack_returns_cancelled_error() {
    let a =
        LinearImage::from_interleaved(PlanarDesc::new((4, 4), ChannelLayout::Mono), vec![1.0; 16]);
    let mut invalid_pixels = vec![2.0; 16];
    invalid_pixels[0] = f32::NAN;
    let b =
        LinearImage::from_interleaved(PlanarDesc::new((4, 4), ChannelLayout::Mono), invalid_pixels);
    let cancel = CancelToken::new();
    cancel.cancel();
    let result = StackConfig::plain(StackConfig::light().combine).stack_images(
        vec![a.into(), b.into()],
        ProgressMonitor::new(ProgressCallback::default(), cancel),
    );
    assert!(matches!(result.unwrap_err(), StackError::Cancelled));
}

/// Spilling frames to disk (mmap) and combining must be **bit-identical** to the all-RAM combine.
/// Exercises σ-clip rejection, noise weighting and a partial coverage map (so the coverage spill
/// round-trips too), mono and RGB, with no normalization and with the global one, whose
/// common-domain medians are then read from mapped planes. A starved budget walks the 150 rows in
/// three chunks of 64, 64 and 22, each read while the one before it is reduced.
#[test]
fn disk_tier_output_is_bit_identical_to_memory_tier() {
    let (w, h, n) = (24usize, 150usize, 12usize);
    for channels in [1, 3] {
        let growth = TrailGrowth {
            min_length_px: 20,
            grow_px: 2,
        };
        for (normalization, trails) in [
            (Normalization::None, None),
            (Normalization::Global, None),
            (Normalization::None, Some(growth)),
        ] {
            let label = format!("{channels} channels, {normalization:?}, {trails:?}");
            let desc = PlanarDesc::new((w, h), ChannelLayout::try_from(channels).unwrap());
            let make_frame = |f: usize| -> StackFrame {
                let mut rng = Rng::seeded(f as u64);
                let planes = (0..channels).map(|channel| {
                    let mut px: Vec<f32> = (0..w * h)
                        .map(|_| {
                            0.2 + (f as f32) * 0.01
                                + channel as f32 * 0.05
                                + (rng.unit_f32() - 0.5) * 0.02
                        })
                        .collect();
                    px[(f * 7 + channel) % (w * h)] = 0.95; // an outlier so rejection fires
                    // The first row of the starved walk's second chunk is brighter in every frame,
                    // and one frame above it is off by less than that step, or by a ramp about
                    // where the clip then cuts: the medians of the row below, in the next chunk,
                    // decide which of its samples stay.
                    for bright in &mut px[64 * w..65 * w] {
                        *bright += 0.4;
                    }
                    if f == 3 {
                        for (x, ramp) in px[63 * w..64 * w].iter_mut().enumerate() {
                            *ramp += if x < 6 { 0.25 } else { 0.55 + 0.004 * x as f32 };
                        }
                    }
                    // A trail across the second chunk alone, which grows to its first row: the
                    // medians the row above reads are then of the other frames.
                    if f == 5 {
                        for trail in &mut px[66 * w..67 * w] {
                            *trail += 0.3;
                        }
                    }
                    px
                });
                let mut image = LinearImage::from_planar_channels(desc, planes.collect::<Vec<_>>());
                // Every third frame was divided by a vignetted flat, whose gain the noise model
                // reads per sample: a mono flat for a mono frame, a mosaic's for a color one.
                if f.is_multiple_of(3) {
                    let divisor = Buffer2::from_fn((w, h), |at| 1.0 - 0.4 * at.x as f32 / w as f32);
                    let cfa = if channels == 1 {
                        CfaType::Mono
                    } else {
                        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb))
                    };
                    image.set_flat_gain(Some(FrameGain::Shared(Arc::new(FlatGain::of_divisor(
                        &divisor,
                        &cfa,
                        |_| false,
                    )))));
                }
                // One frame flags a defect, which the combine leaves out and tallies.
                if f == 1 {
                    image.set_flags(PixelFlags::from_fn(desc.size(), |idx| {
                        if idx == 5 {
                            QualityFlags::DEFECT
                        } else {
                            QualityFlags::default()
                        }
                    }));
                }
                // Every other frame gets a partial coverage map (warped-border emulation).
                let quality = if f.is_multiple_of(2) {
                    let mut coverage = Buffer2::new_filled((w, h), 1.0f32);
                    coverage[0] = 0.0;
                    FrameQuality::from_coverage(coverage)
                } else {
                    FrameQuality::None
                };
                stack_frame(image, quality)
            };
            let light = StackConfig::light();
            let Combine::RejectedMean {
                rejection, small_n, ..
            } = light.combine
            else {
                unreachable!("lights are clipped");
            };
            let config = StackConfig {
                combine: Combine::RejectedMean {
                    rejection,
                    small_n,
                    trails,
                },
                normalization,
                ..light
            };

            // `make_frame` is deterministic, so each tier's frames built from it are identical.
            let ram = combine((0..n).map(make_frame).collect(), &config).unwrap();

            let scratch = TempDir::new("lumos_tier_test");
            let run_scratch = RunScratch::create(&scratch.join("cache")).unwrap();
            let spilled = |memory: u64| {
                let stored = (0..n)
                    .map(make_frame)
                    .map(|f| {
                        FrameWrite {
                            image: &f.image,
                            quality: f.quality.as_ref(),
                            set: SetKind::Unwarped,
                            admitted: f.admitted,
                        }
                        .write(&run_scratch)
                        .unwrap()
                    })
                    .collect();
                let tier = StorageTier::Spilled {
                    scratch: RunScratch::create(&scratch.join("cache")).unwrap(),
                    combine: CombineBudget::new(Budget::of_memory(memory, 1)),
                };
                let set =
                    StoredSet::of_stage(stored, 0, tier, ProgressMonitor::unattended()).unwrap();
                config.begin(n).unwrap().combine(set).unwrap().product
            };
            let disk = spilled(1 << 30);
            assert_eq!(disk.report.memory.overcommit_bytes, 0, "{label}");
            assert_eq!(
                ram.report
                    .combine
                    .excluded_samples
                    .count(QualityFlags::DEFECT),
                channels as u64,
                "{label}: the flagged pixel is left out in each channel"
            );
            assert_eq!(ram.report.combine, disk.report.combine, "{label}");
            // Five rows of the trail and what grows from it, in each channel.
            assert_eq!(
                ram.report.combine.trail_samples,
                trails.map_or(0, |_| (5 * w * channels) as u64),
                "{label}"
            );
            // With no memory at all the floor of 64 rows holds past the budget: the resident image,
            // weight and inverse variance planes, the coverage plane the gather writes and the
            // flag byte a pixel no frame reached is flagged in, 24 × 150 × (12c + 5) B, beside two
            // chunks (the one reduced and the next one read) of 64 rows of every channel of the
            // 12 frames and the six coverage-and-confidence pairs, 2 × 24 × 64 × (48c + 48) B, and
            // of the one frame's flags, 2 × 24 × 64 B; the four flat gain grids are read where
            // they are mapped, in no chunk: 190 656c + 168 528 B in all, and a combine scratch for
            // the 12 frames on each worker of the pool, 407 × 12 + 8 × 12² + 8 = 6044 B. The clip
            // reads the image around each pixel: a row more either side in both chunks,
            // 4 × 24 × (48c + 49) B, and 2 × 4 B a pixel of a band of 16 rows a worker with the row
            // either side. Growing trails hold a word a row of each frame and four masks of two
            // words a row. The stack is the same.
            let band = (16 * par::threads()).min(h);
            let around = 4 * w * (48 * channels + 49) + 8 * w * (band + 2);
            let masks = trails.map_or(0, |_| 8 * h * (n + 4 * 2));
            let starved = spilled(0);
            assert_eq!(ram.report.combine, starved.report.combine, "{label}");
            assert_eq!(
                starved.report.memory.overcommit_bytes,
                190_656 * channels as u64
                    + 168_528
                    + par::threads() as u64 * 6044
                    + (around + masks) as u64,
                "{label}"
            );
            for channel in 0..channels {
                assert_eq!(
                    bits(ram.image.channel(channel).pixels()),
                    bits(starved.image.channel(channel).pixels()),
                    "{label}: starved channel {channel} differs"
                );
            }

            let bits = |plane: &Buffer2<f32>| bits(plane.pixels());
            assert_eq!(
                bits(
                    &ram.coverage
                        .as_ref()
                        .unwrap()
                        .to_plane(0, ram.image.desc().size())
                ),
                bits(
                    &disk
                        .coverage
                        .as_ref()
                        .unwrap()
                        .to_plane(0, disk.image.desc().size())
                ),
                "{label}: coverage differs"
            );
            let ram_variance = ram.inverse_variance.as_ref().unwrap();
            let disk_variance = disk.inverse_variance.as_ref().unwrap();
            for channel in 0..channels {
                assert_eq!(
                    bits(ram.image.channel(channel)),
                    bits(disk.image.channel(channel)),
                    "{label}: stacked channel {channel} differs"
                );
                assert_eq!(
                    bits(ram.weight.as_ref().unwrap().map.channel(channel)),
                    bits(disk.weight.as_ref().unwrap().map.channel(channel)),
                    "{label}: weight channel {channel} differs"
                );
                assert_eq!(
                    bits(ram_variance.channel(channel)),
                    bits(disk_variance.channel(channel)),
                    "{label}: variance channel {channel} differs"
                );
            }
        }
    }
}
