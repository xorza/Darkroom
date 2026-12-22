use common::TempDir;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::frame_gate::FrameGate;
use crate::frame::admitted::Admitted;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::run_scratch::RunScratch;
use crate::frame_store::storage_tier::{CombineBudget, StorageTier};
use crate::frame_store::stored_frame::{FrameWrite, SetKind};
use crate::frame_store::stored_image::StoredImage;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::memory::budget::Budget;
use crate::pipeline::pipeline_frame::PipelineFrame;

/// A parked frame reaches the warp read back whole: its planes in RAM, not the map's pages,
/// holding what was parked, and its flags with them.
#[test]
fn a_parked_frame_is_read_back_whole_before_its_warp() {
    let dir = TempDir::new("pipeline_frame_source");
    let scratch = RunScratch::create(dir.path()).unwrap();
    let desc = PlanarDesc::new((3, 2), ChannelLayout::Rgb);
    let mut image = LinearImage::from_planar_channels(
        desc,
        [
            vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            vec![6.0; 6],
            vec![-1.0; 6],
        ],
    );
    image.set_flags(PixelFlags::of_non_finite(
        desc.size(),
        &[&[0.0, 0.0, f32::NAN, 0.0, 0.0, 0.0]],
    ));
    let stored = StoredImage::write(&image, image.flags(), &scratch).unwrap();
    let mapped: Vec<*const f32> = stored.planes().map(<[f32]>::as_ptr).collect();
    let resident = PipelineFrame::Spilled(stored).into_resident();
    assert_eq!(resident.desc(), desc);
    for (channel, &pointer) in mapped.iter().enumerate() {
        let plane = resident.channel(channel).pixels();
        assert_ne!(plane.as_ptr(), pointer, "channel {channel} reads the map");
        assert_eq!(plane, image.channel(channel).pixels());
    }
    assert_eq!(resident.flags().unwrap().count(QualityFlags::NO_DATA), 1);
}

/// How a reference reaches its store: in hand, as the single pass takes it, or parked by
/// [`PipelineFrame::parked`], written for its parking or in the planes the decode cache keeps.
#[derive(Debug, Clone, Copy)]
enum Arrival {
    InHand,
    Written,
    Kept,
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
            let stored = frame
                .store_reference(&tier, Admitted::measure(&image))
                .unwrap();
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
    let stored = PipelineFrame::Resident(plain.clone())
        .store_reference(&spill(), Admitted::measure(&plain))
        .unwrap();
    assert!(stored.quality.is_none());
    assert!(stored.flags().is_none());
    assert!(stored.samples.is_none());
}
