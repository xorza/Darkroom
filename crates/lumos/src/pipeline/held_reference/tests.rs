use arrayvec::ArrayVec;
use common::TempDir;
use glam::{DVec2, IVec2};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::frame_gate::FrameGate;
use crate::combine::normalization::star_gain;
use crate::frame::admitted::Admitted;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::run_scratch::RunScratch;
use crate::frame_store::set_tier::FrameHome;
use crate::frame_store::stored_frame::{FrameWrite, SetKind, StoredFrame};
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::ingest::parked_image::ParkedImage;
use crate::internals::assertions::assert_close;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::frame_registrar::{Parked, ParkedLight};
use crate::pipeline::frame_registration::FrameRegistration;
use crate::pipeline::framing::OutputFrame;
use crate::pipeline::held_reference::{
    HeldImage, HeldReference, OnAnchor, OwnPixels, ReferenceLight,
};
use crate::pipeline::master_grid::MasterGrid;
use crate::registration::match_idxs::MatchIdxs;
use crate::registration::registration_result::{RegistrationResult, StarMatch};
use crate::registration::resample::warp_config::WarpConfig;
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::star_detection::centroid::star_photometry::{MeasuredStar, StarFlux, StarPhotometry};
use crate::star_detection::star::Star;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// How a reference comes to be held: in hand, as the single pass takes it, or parked by
/// [`ParkedImage::parked`], written for its parking or in the planes the decode cache keeps.
#[derive(Debug, Clone, Copy)]
enum Arrival {
    InHand,
    Written,
    Kept,
}

/// The reference held as `held`, of the pixels of `image`, stored at `home`.
fn stored(home: FrameHome<'_>, held: HeldImage, image: &LinearImage) -> StoredFrame {
    let light = DetectedLight {
        image: held,
        stars: Vec::new(),
        admitted: Admitted::measure(image),
        detection: DetectionDiagnostics::default(),
        calibration: None,
        mosaic: None,
    };
    let desc = image.desc();
    let grid = MasterGrid::new(
        OutputFrame::reference(desc.size()),
        DVec2::ZERO,
        desc,
        WarpConfig::default(),
    );
    let light = ReferenceLight {
        idx: 0,
        light,
        on_anchor: None,
    };
    let reference = HeldReference::new(light, &grid, home, OwnPixels::Dropped, true).unwrap();
    assert!(reference.photometry().is_none(), "no star measured a width");
    let ParkedLight { parked, .. } = reference.park(home, None, OwnPixels::Dropped).unwrap();
    let Parked::Stacked {
        frame,
        source: None,
        registration: FrameRegistration::Reference {
            origin: IVec2::ZERO,
        },
    } = parked
    else {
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
    let scratch = RunScratch::create(dir.path()).unwrap();
    let disk = FrameHome::Disk(&scratch);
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
        for (label, home, arrival) in [
            ("ram", FrameHome::Memory, Arrival::InHand),
            ("ram, parked", FrameHome::Memory, Arrival::Written),
            ("spill", disk, Arrival::InHand),
            ("parked", disk, Arrival::Written),
            ("kept", disk, Arrival::Kept),
        ] {
            let frame = match arrival {
                Arrival::InHand => ParkedImage::Resident(image.clone()),
                Arrival::Written => ParkedImage::parked(disk, light(None)).unwrap(),
                Arrival::Kept => ParkedImage::parked(disk, light(Some(kept()))).unwrap(),
            };
            let stored = stored(home, HeldImage::from(frame), &image);
            assert_eq!(
                stored.is_mapped(),
                matches!(home, FrameHome::Disk(_)),
                "{label}"
            );
            let gate = FrameGate::of_chunk(&FrameChunk::borrowed(&stored, 0..4));
            assert_eq!(
                (0..4).map(|idx| gate.confidence(idx)).collect::<Vec<_>>(),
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
        disk,
        HeldImage::from(ParkedImage::Resident(plain.clone())),
        &plain,
    );
    assert!(stored.quality.is_none());
    assert!(stored.flags().is_none());
    assert!(stored.samples.is_none());
}

/// The gain between two lights is the same through an anchor's stars as from the reference's own.
/// The reference has twice the anchor's scale and the light three times, so a star's flux on the
/// anchor's pixels is a quarter and a ninth of theirs, and the light's scale to the reference's is
/// 3/2. The anchor's star `i` is the reference's `5·i mod 12` and the light's `7·i mod 13`; its
/// thirteenth is not among the reference's, and holds nothing. The light sees 0.8 of the
/// reference's flux, so its samples take `1/0.8·(3/2)²` = 2.8125, the pairs being equal.
#[test]
fn a_gain_through_an_anchor_equals_the_direct_one() {
    let place = |star: usize| DVec2::new((star % 4) as f64, (star / 4) as f64) * 30.0 + 20.0;
    let anchor: Vec<Star> = (0..13).map(|star| Star::at(place(star))).collect();
    let (on_reference, on_light) = (|star: usize| star * 5 % 12, |star: usize| star * 7 % 13);
    let photometry = |count: usize, scale: f64, share: f64, idx: &dyn Fn(usize) -> usize| {
        let mut stars = vec![None; count];
        for star in 0..count {
            let flux = 1000.0 * (1.0 + star as f64);
            stars[idx(star)] = Some(MeasuredStar {
                pos: place(star) * scale,
                fluxes: Some(ArrayVec::from_iter([StarFlux {
                    flux: flux * share,
                    sigma: 1.0,
                }])),
            });
        }
        StarPhotometry {
            stars: stars.into_iter().map(Option::unwrap).collect(),
        }
    };
    let reference = photometry(12, 2.0, 1.0, &on_reference);
    let light = photometry(13, 3.0, 0.8, &on_light);
    let registration = |scale: f64, count: usize, idxs: &dyn Fn(usize) -> MatchIdxs| {
        let matches = (0..count)
            .map(|star| StarMatch {
                idxs: idxs(star),
                residual: 0.0,
            })
            .collect();
        let warp = WarpTransform::from(Transform::scale(DVec2::splat(scale)));
        RegistrationResult::new(warp, matches)
    };
    let direct = registration(1.5, 12, &|star| MatchIdxs {
        reference: on_reference(star),
        target: on_light(star),
    });
    let on_anchor = OnAnchor {
        registration: Box::new(registration(2.0, 12, &|star| MatchIdxs {
            reference: star,
            target: on_reference(star),
        })),
        stars: &anchor,
    };
    let light_on_anchor = registration(3.0, 13, &|star| MatchIdxs {
        reference: star,
        target: on_light(star),
    });

    let through = on_anchor.photometry(&reference);
    assert_eq!(through.stars.len(), 13);
    assert!(through.stars[12].fluxes.is_none());
    let first = through.stars[0].fluxes.as_ref().unwrap()[0];
    assert_eq!((first.flux, first.sigma), (250.0, 0.25));

    let gain = star_gain::measured(&reference, &light, &direct).unwrap()[0];
    assert_close!(gain.gain, 2.8125, 1e-6);
    let anchored = star_gain::measured(&through, &light, &light_on_anchor).unwrap()[0];
    assert_close!(anchored.gain, gain.gain, 1e-6);
    assert_close!(
        anchored.relative_error,
        gain.relative_error,
        1e-12 * gain.relative_error
    );
}
