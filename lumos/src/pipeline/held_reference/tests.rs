use common::TempDir;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::frame_gate::FrameGate;
use crate::frame::admitted::Admitted;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::run_scratch::RunScratch;
use crate::frame_store::storage_tier::{CombineBudget, StorageTier};
use crate::frame_store::stored_frame::{FrameWrite, SetKind, StoredFrame};
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::memory::budget::Budget;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::frame_registrar::{Parked, ParkedLight};
use crate::pipeline::held_reference::{HeldImage, HeldReference};
use crate::pipeline::pipeline_frame::PipelineFrame;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// How a reference comes to be held: in hand, as the single pass takes it, or parked by
/// [`PipelineFrame::parked`], written for its parking or in the planes the decode cache keeps.
#[derive(Debug, Clone, Copy)]
enum Arrival {
    InHand,
    Written,
    Kept,
}

/// The reference held as `held`, of the pixels of `image`, stored in `tier`.
fn stored(tier: &StorageTier, held: HeldImage, image: &LinearImage) -> StoredFrame {
    let light = DetectedLight {
        image: held,
        stars: Vec::new(),
        admitted: Admitted::measure(image),
        detection: DetectionDiagnostics::default(),
        calibration: None,
    };
    let reference = HeldReference::new(0, light, true);
    assert!(reference.photometry().is_none(), "no star measured a width");
    let ParkedLight { parked, .. } = reference.park(tier, None).unwrap();
    let Parked::Reference(frame) = parked else {
        panic!("a reference parks as one: {parked:?}");
    };
    frame
}

/// A reference leaves out what the warp leaves out of every other frame and keeps the flags it
/// carries, on either tier, whether parked on disk in planes the decode cache keeps or ones
/// written for it. Four pixels, the second a cosmic ray: a mask of the excluded flags gathers
/// every pixel but that one, and the flags the mask reads stay, the first's saturation among
/// them. A reference with no flag, which carries no quality, gathers no samples on the spilled
/// tier, as normalization samples the pixels the warped frames share.
#[test]
fn a_reference_leaves_out_the_excluded_and_keeps_the_carried() {
    let dir = TempDir::new("frame_tier_reference");
    let spill = || StorageTier::Spilled {
        scratch: RunScratch::create(dir.path()).unwrap(),
        combine: CombineBudget::new(Budget::of_memory(1 << 20, 1)),
    };
    let desc = PlanarDesc::new((4, 1), ChannelLayout::Mono);
    let kept_scratch = RunScratch::create(dir.path()).unwrap();
    for saturated in [false, true] {
        let mut image = LinearImage::from_interleaved(desc, vec![0.5, 0.25, 0.75, 1.0]);
        image.set_flags(PixelFlags::from_fn(desc.size(), |idx| match idx {
            0 if saturated => QualityFlags::SATURATED,
            1 => QualityFlags::COSMIC_RAY,
            _ => QualityFlags::default(),
        }));
        let light = |kept| Loaded {
            image: image.clone(),
            kept,
        };
        let kept = || {
            let frame = FrameWrite {
                image: &image,
                quality: FrameQuality::for_unwarped(image.flag_counts()),
                set: SetKind::Unwarped,
                admitted: Admitted::measure(&image),
            };
            Box::new(frame.write(&kept_scratch).unwrap())
        };
        for (label, tier, arrival) in [
            ("ram", StorageTier::UNPLANNED, Arrival::InHand),
            ("spill", spill(), Arrival::InHand),
            ("parked", spill(), Arrival::Written),
            ("kept", spill(), Arrival::Kept),
        ] {
            let frame = match arrival {
                Arrival::InHand => PipelineFrame::Resident(image.clone()),
                Arrival::Written => PipelineFrame::parked(&tier, light(None)).unwrap(),
                Arrival::Kept => PipelineFrame::parked(&tier, light(Some(kept()))).unwrap(),
            };
            let stored = stored(&tier, HeldImage::from(frame), &image);
            let gate = FrameGate::of_chunk(&FrameChunk::borrowed(&stored, 0..4), 0);
            assert_eq!(
                (0..4)
                    .map(|idx| gate.sample(idx).map(|sample| sample.confidence))
                    .collect::<Vec<_>>(),
                [Some(1.0), None, Some(1.0), Some(1.0)],
                "{label} {saturated}"
            );
            let first = if saturated {
                QualityFlags::SATURATED.byte()
            } else {
                0
            };
            assert_eq!(
                stored.flags().unwrap().chunk(0..4),
                [first, QualityFlags::COSMIC_RAY.byte(), 0, 0],
                "{label} {saturated}"
            );
            assert!(stored.samples.is_none(), "{label} {saturated}");
        }
    }
    let plain = LinearImage::from_interleaved(desc, vec![0.5, 0.25, 0.75, 1.0]);
    let stored = stored(
        &spill(),
        HeldImage::from(PipelineFrame::Resident(plain.clone())),
        &plain,
    );
    assert!(stored.quality.is_none());
    assert!(stored.flags().is_none());
    assert!(stored.samples.is_none());
}
