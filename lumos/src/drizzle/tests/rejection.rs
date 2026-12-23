//! A drizzle held to its registered stack, on forward-model dithered frames.

use super::*;
use crate::drizzle::blot_rejection::BlotRejection;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::metadata::image_provenance::{
    ColorProvenance, DemosaicProvenance, ImageProvenance, RowOrder, SourceProvenance,
};
use crate::internals::cfa::make_cfa;
use crate::internals::synthetic::camera::Camera;
use crate::internals::synthetic::observe::{Observation, render};
use crate::internals::synthetic::scene::{BgField, Placement, Scatter, Scene};
use crate::internals::test_rng::TestRng;
use glam::DVec2;

const SIZE: USize2 = USize2::new(160, 160);
const SKY: f32 = 0.02;
const FRAMES: usize = 12;

/// Twelve frames of one field, each dithered by up to 2 pixels.
#[derive(Debug)]
struct Lights {
    scene: Scene,
    images: Vec<LinearImage>,
    transforms: Vec<Transform>,
}

impl Lights {
    /// `camera`'s, the seeing of each third of the frames wider than the last by `seeing_step`.
    fn taken(camera: &Camera, flux: (f32, f32), seeing_step: f32) -> Self {
        let scene = Scene::scatter(
            SIZE,
            Scatter {
                count: 60,
                flux,
                placement: Placement::Uniform { margin: 12.0 },
                seed: 0,
            },
            BgField::Uniform { level: SKY },
        );
        let mut rng = TestRng::new(9);
        let mut dither = || rng.next_f64() * 4.0 - 2.0;
        let transforms: Vec<Transform> = (0..FRAMES)
            .map(|_| Transform::translation(DVec2::new(dither(), dither())))
            .collect();
        let images = transforms
            .iter()
            .enumerate()
            .map(|(idx, transform)| {
                let observation = Observation {
                    transform: transform.inverse(),
                    seeing_scale: 1.0 + seeing_step * (idx % 3) as f32,
                    ..Observation::reference(idx as u64)
                };
                render(&scene, camera, &observation).image
            })
            .collect();
        Self {
            scene,
            images,
            transforms,
        }
    }

    /// What `product`, drizzled at `scale`, holds over `sky` in `channel` within 4 input pixels of
    /// each star, summed.
    fn star_flux(&self, product: &StackProduct, scale: usize, channel: usize, sky: f64) -> f64 {
        let reach = 4 * scale;
        let plane = product.image.channel(channel);
        let centres = self
            .scene
            .sources
            .iter()
            .map(|source| (scale as f64 * source.pos).as_usizevec2());
        centres
            .flat_map(|at| {
                (at.y - reach..=at.y + reach)
                    .flat_map(move |y| (at.x - reach..=at.x + reach).map(move |x| (x, y)))
            })
            .map(|at| f64::from(plane[at]) - sky)
            .sum()
    }
}

/// Stars of clean frames keep their flux under the default rejection: undersampled, where the
/// phase of the dither moves a peak, and under seeing that widens by 40 % over the set, where the
/// sharp frames' peaks lie far past their own noise from the stack's. Held to 0.05 % of the drizzle
/// that rejects nothing. A clip of the drizzled frames lost 1.9 % of the first, and bands blind to
/// the frames' scatter 4 % of the second.
#[test]
fn clean_stars_keep_their_flux() {
    for (fwhm, brightest, seeing_step) in [(1.5, 1.5, 0.0), (4.0, 10.0, 0.2)] {
        let lights = Lights::taken(&Camera::realistic(fwhm), (0.05, brightest), seeing_step);
        let drizzled = |rejection| {
            drizzle_after(
                StackConfig::light(),
                drizzle_frames(lights.images.clone(), &lights.transforms),
                &DrizzleConfig {
                    rejection,
                    ..usual_config(Kernel::Square)
                },
            )
            .unwrap()
        };
        let [held, free] = [Some(BlotRejection::default()), None]
            .map(|rejection| lights.star_flux(&drizzled(rejection), 2, 0, f64::from(SKY)));
        assert!(
            (held / free - 1.0).abs() < 5e-4,
            "FWHM {fwhm}: {held} of {free}"
        );
    }
}

/// Mosaics exposed at 1, 0.8 and 1.25 of the first one's light drizzle to the first one's scale:
/// each color's stars carry what they do when every frame is exposed alike, within 1 %. Each
/// frame's gain is the one the stack of the demosaiced frames measured. Nothing of that demosaic is
/// left in what the product says of itself.
#[test]
fn a_mosaic_drizzle_takes_each_frame_at_its_gain() {
    let mosaic = Mosaic::Bayer(BayerPattern::Rggb);
    let camera = Camera {
        cfa_type: CfaType::Mosaic(mosaic),
        ..Camera::realistic(3.0)
    };
    let lights = Lights::taken(&camera, (0.5, 5.0), 0.0);
    let drizzled = |gains: [f32; 3]| {
        let frames = lights
            .images
            .iter()
            .zip(&lights.transforms)
            .enumerate()
            .map(|(idx, (image, transform))| {
                let gain = gains[idx % 3];
                let pixels = image.channel(0).iter().map(|value| value * gain).collect();
                let mut exposed = make_cfa(SIZE, pixels, CfaType::Mosaic(mosaic));
                exposed
                    .metadata
                    .derived
                    .set_provenance(Some(ImageProvenance {
                        source: SourceProvenance::CameraRaw,
                        color: ColorProvenance::SensorCfa,
                        clipped: false,
                        demosaic: DemosaicProvenance::None,
                        row_order: RowOrder::TopDown,
                    }));
                DrizzleFrame::new(exposed, warp_of(*transform))
            })
            .collect();
        DrizzleConfig {
            rejection: Some(BlotRejection::default()),
            ..kernel_config(Kernel::Square, 1.0, 1.0)
        }
        .drizzle_cfa_images(
            frames,
            &RegisteredPass::default(),
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap()
    };
    let [alike, apart] = [[1.0; 3], [1.0, 0.8, 1.25]].map(drizzled);
    let provenance = apart.image.metadata.derived.provenance().unwrap();
    assert_eq!(provenance.color, ColorProvenance::SensorRgb);
    assert_eq!(provenance.demosaic, DemosaicProvenance::CfaDrizzle);
    assert_eq!(apart.report.combine.aperture_variance_ratio, None);
    for channel in 0..3 {
        let [alike, apart] =
            [&alike, &apart].map(|product| lights.star_flux(product, 1, channel, f64::from(SKY)));
        assert!(
            (apart / alike - 1.0).abs() < 0.01,
            "channel {channel}: {apart} against {alike}"
        );
    }
}
