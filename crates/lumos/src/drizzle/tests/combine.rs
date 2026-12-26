use glam::{DVec2, USizeVec2};

use super::*;
use crate::drizzle::blot_rejection::BlotRejection;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use imaginarium::ChannelLayout;

/// A value in [0, 1) for each index, spread with no structure a kernel could resonate with.
fn hash_unit(idx: usize) -> f32 {
    ((idx.wrapping_mul(2_654_435_761) >> 8) & 0xffff) as f32 / 65536.0
}

/// A frame of `size` whose pixels lie in [1, 2), different for each `seed`.
fn textured_image(size: USize2, seed: usize) -> LinearImage {
    let pixels = (0..size.pixel_count())
        .map(|i| 1.0 + hash_unit(i + seed * size.pixel_count()))
        .collect();
    mono_image(size, pixels)
}

/// After a stack that scales, weighs and rejects nothing, a drizzle is every frame's drops in one
/// set of sums, bit for bit.
#[test]
fn a_drizzle_after_a_plain_stack_is_the_drizzle_alone() {
    let size = USize2::new(16, 16);
    let transforms = [
        DVec2::new(0.3, -0.2),
        DVec2::new(-0.7, 0.45),
        DVec2::new(0.15, 0.8),
        DVec2::new(-0.4, -0.6),
    ]
    .map(Transform::translation);
    let images: Vec<LinearImage> = (0..4).map(|frame| textured_image(size, frame)).collect();
    for kernel in Kernel::ALL {
        let config = DrizzleConfig {
            fill_value: -1.0,
            ..usual_config(kernel)
        };
        let mut acc = accumulator(PlanarDesc::new(size, ChannelLayout::Mono), config);
        for (image, transform) in images.iter().zip(&transforms) {
            acc.add_image(image.clone(), transform, None);
        }
        let alone = acc.finalize();
        let after = drizzle_plain(drizzle_frames(images.clone(), &transforms), &config).unwrap();
        assert_eq!(after.image.channel(0), alone.image.channel(0), "{kernel:?}");
        assert_eq!(weight_plane(&after), weight_plane(&alone), "{kernel:?}");
    }
}

/// Four frames of 0.5 electrons a unit hold 2 behind a unit of their mean, and a drizzle at scale 2
/// shares each pixel's among four: 0.5, where one at scale 1 holds the stack's 2.
#[test]
fn a_drizzled_pixel_holds_its_share_of_the_electrons() {
    let size = USize2::new(8, 8);
    for (scale, expected, side) in [(1.0, 2.0, 3.76), (2.0, 0.5, 1.88)] {
        let images = (0..4)
            .map(|frame| {
                let mut image = textured_image(size, frame);
                image.metadata.header.egain = Some(0.5);
                image.metadata.header.pixel_size_x = Some(3.76);
                image.metadata.header.pixel_size_y = Some(3.76);
                image.metadata.derived.set_domain(Some(SampleDomain {
                    scale: 1.0,
                    origin: ScaleOrigin::Declared,
                    pedestal: Pedestal::Removed,
                    unit: None,
                }));
                image
            })
            .collect();
        let frames = drizzle_frames(images, &[Transform::translation(DVec2::ZERO); 4]);
        let config = kernel_config(Kernel::Square, scale, 1.0);
        let header = drizzle_plain(frames, &config)
            .unwrap()
            .image
            .metadata
            .header;
        assert_eq!(header.egain, Some(expected), "scale {scale}");
        assert_eq!(
            (header.pixel_size_x, header.pixel_size_y),
            (Some(side), Some(side))
        );
        assert_eq!(header.stack.unwrap().frame_count, 4);
    }
}

/// A frame that reaches a cell by a sliver weighs in by its sliver. Frame A, a flat 2, copies onto
/// the grid at weight 1. Frame B, a flat 8, is shifted by 0.9 along x: column 0 meets only the
/// first tenth of B's pixel 0, at weight 0.1, so it reads `(1·2 + 0.1·8) / 1.1 = 28/11`, and every
/// other column meets 0.9 and 0.1 of two pixels, weight 1, and reads `(2 + 8) / 2 = 5`. An equal
/// vote per frame would read 5 at column 0 too.
///
/// Four roundings reach the result: the sliver weight's two (the overlap in f64, then into f32),
/// B's drizzled value and the mean. Each moves it by less than 3ε: `6/1.1²·0.1ε`, `8·0.1/1.1·ε`
/// and half an ulp of 28/11.
#[test]
fn a_sliver_frame_weighs_in_by_its_sliver() {
    let size = USize2::new(8, 8);
    let product = drizzle_plain(
        drizzle_frames(
            vec![constant_image(size, 2.0), constant_image(size, 8.0)],
            &[
                Transform::identity(),
                Transform::translation(DVec2::new(0.9, 0.0)),
            ],
        ),
        &kernel_config(Kernel::Turbo, 1.0, 1.0),
    )
    .unwrap();
    let out = product.image.channel(0);
    let bound = 4.0 * 3.0 * f32::EPSILON;
    for y in 0..8 {
        let sliver = out[(0, y)];
        assert!(
            (sliver - 28.0 / 11.0).abs() <= bound,
            "row {y}: column 0 reads {sliver}"
        );
        for x in 1..8 {
            assert!(
                (out[(x, y)] - 5.0).abs() <= bound,
                "({x}, {y}): {}",
                out[(x, y)]
            );
        }
    }
}

/// A satellite trail in one frame of ten is rejected. Ten dithered frames of a sky at 1 with noise
/// ±0.005, and frame 3 crossed by a trail of 100 along input row 64, columns 40 to 87. A cell the
/// trail reaches by any share `a` reads `1 + 99a` in that frame, hundreds of σ off. The light
/// preset's clip keeps it out of the stack, the 48 pixels lie far from what that says, and every
/// cell reads the sky to within the noise, as it does where the trail clipped and its pixels are
/// flagged. The plain mean shows the trail, so the fixture does reach the drizzle. The frame leaves
/// sky beyond the trail's 30-pixel reach in the noise estimate's coarsest layer, which noise
/// weighting needs.
#[test]
fn a_satellite_trail_in_one_frame_is_rejected() {
    const FRAMES: usize = 10;
    const TRAIL_FRAME: usize = 3;

    let size = USize2::new(128, 128);
    let images: Vec<LinearImage> = (0..FRAMES)
        .map(|f| {
            let mut pixels: Vec<f32> = (0..size.pixel_count())
                .map(|i| 1.0 + 0.01 * (hash_unit(i + f * size.pixel_count()) - 0.5))
                .collect();
            if f == TRAIL_FRAME {
                for x in 40..88 {
                    pixels[size.idx_of(USizeVec2::new(x, 64))] = 100.0;
                }
            }
            mono_image(size, pixels)
        })
        .collect();
    let transforms: Vec<Transform> = (0..FRAMES)
        .map(|f| {
            Transform::translation(DVec2::new(
                (f as f64 * 0.37).fract() - 0.5,
                (f as f64 * 0.71).fract() - 0.5,
            ))
        })
        .collect();
    let config = DrizzleConfig {
        fill_value: -1.0,
        ..usual_config(Kernel::Turbo)
    };
    let stack = StackConfig {
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let rejecting = DrizzleConfig {
        rejection: Some(BlotRejection::default()),
        ..config
    };
    let mut clipped = images.clone();
    for image in &mut clipped {
        image.metadata.derived.set_saturation_flagged(true);
    }
    clipped[TRAIL_FRAME].set_flags(PixelFlags::from_fn(size, |idx| {
        if images[TRAIL_FRAME].channel(0)[idx] == 100.0 {
            QualityFlags::SATURATED
        } else {
            QualityFlags::default()
        }
    }));
    let [rejected, of_clipped] = [images.clone(), clipped].map(|images| {
        let frames = drizzle_frames(images, &transforms);
        drizzle_after(stack, frames, &rejecting).unwrap()
    });
    let plain = drizzle_plain(drizzle_frames(images, &transforms), &config).unwrap();
    let report = rejected.report.drizzle.unwrap();
    assert_eq!(report.masked_pixels, 48, "the trail and nothing else");
    assert_eq!(report.unconverged_points, 0);
    // r = 2·0.8 = 1.6: r/(1 − 1/(3r)) = 1.6·4.8/3.8 = 192/95.
    assert_eq!(report.noise_correlation, Some(192.0 / 95.0));
    assert_eq!(plain.report.drizzle.unwrap().masked_pixels, 0);
    assert_eq!(of_clipped.report.drizzle.unwrap().masked_pixels, 48);
    for product in [&rejected, &of_clipped] {
        for (idx, &value) in product.image.channel(0).pixels().iter().enumerate() {
            assert!(
                value == -1.0 || (value - 1.0).abs() <= 0.005,
                "pixel {idx}: {value}"
            );
        }
    }
    let brightest = plain
        .image
        .channel(0)
        .pixels()
        .iter()
        .copied()
        .fold(0.0f32, f32::max);
    assert!(
        brightest > 5.0,
        "the plain mean shows no trail: {brightest}"
    );
}
