use imaginarium::{ChannelLayout, PlanarDesc};

use crate::image::linear_image::LinearImage;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::metadata::mosaic_noise::MosaicNoise;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::image_ops::color_calibration::color_balance::ColorBalance;
use crate::image_ops::color_calibration::neutralize_bg::NeutralizeBg;
use crate::image_ops::color_calibration::scnr::Scnr;
use crate::image_ops::denoise::Denoise;
use crate::image_ops::error::OpError;
use crate::image_ops::extract_bg::{BgMode, ExtractBg};
use crate::image_ops::hdr::Hdr;
use crate::image_ops::local_contrast::LocalContrast;
use crate::image_ops::stretch::{ColorMode, Stretch, StretchMethod};
use crate::internals::images::mono_image;
use common::USize2;

/// An op under test, applied in place.
type Op = fn(&mut LinearImage) -> Result<(), OpError>;

/// Every op that changes the samples drops what no longer describes them. A 128 × 128 RGB frame with a
/// quantization σ and a mosaic noise leaves each op with neither. Its scale of 65535 ADU, 131070
/// electrons a unit at 2 e⁻/ADU, holds after a denoise and, with the pedestal unknown, after an offset;
/// a gain or a curve leaves no scale at all. The background tiles are 16 px, so the frame holds 64 of
/// them and its gradient is there to remove.
#[test]
fn every_op_drops_the_facts_of_the_samples_it_changed() {
    let domain = |pedestal| SampleDomain {
        scale: 65_535.0,
        origin: ScaleOrigin::Declared,
        pedestal,
        unit: Some("ADU".to_owned()),
    };
    let desc = PlanarDesc::new((128, 128), ChannelLayout::Rgb);
    let frame = || {
        let mut image = LinearImage::from_interleaved(
            desc,
            (0..desc.sample_count())
                .map(|idx| {
                    let (pixel, channel) = (idx / 3, idx % 3);
                    let (x, y) = (pixel % 128, pixel / 128);
                    0.1 + 0.05 * channel as f32
                        + x as f32 / 2048.0
                        + ((x * 7 + y * 13) % 17) as f32 / 400.0
                })
                .collect(),
        );
        image
            .metadata
            .derived
            .set_quantization_sigma(Some(1.0 / 65_536.0));
        image.metadata.derived.set_mosaic_noise(Some(MosaicNoise {
            bg: [BgSplit::of_sigma(0.01); 3],
            sky: [0.1, 0.15, 0.2],
            quantization_sigma: Some(1.0 / 65_536.0),
            photosite_shares: [0.25, 0.5, 0.25],
        }));
        image
            .metadata
            .derived
            .set_domain(Some(domain(Pedestal::Removed)));
        image.metadata.header.egain = Some(2.0);
        image
    };
    assert_eq!(frame().metadata.electrons_per_unit(), Some(131_070.0));
    let kept = Some(domain(Pedestal::Removed));
    let shifted = Some(domain(Pedestal::Unknown));
    let ops: [(&str, Option<SampleDomain>, Op); 10] = [
        ("stretch", None, |image| Stretch::default().apply(image)),
        ("stretch of each channel", None, |image| {
            Stretch {
                color: ColorMode::PerChannel,
                ..Stretch::default()
            }
            .apply(image)
        }),
        ("denoise", kept, |image| Denoise::default().apply(image)),
        ("background extraction", shifted.clone(), |image| {
            ExtractBg {
                tile_size: 16,
                ..ExtractBg::default()
            }
            .apply(image)
        }),
        ("background division", None, |image| {
            ExtractBg {
                tile_size: 16,
                mode: BgMode::Divide,
                ..ExtractBg::default()
            }
            .apply(image)
        }),
        ("local contrast", None, |image| {
            LocalContrast::default().apply(image)
        }),
        ("hdr", None, |image| Hdr::default().apply(image)),
        ("color balance", None, |image| {
            ColorBalance::Gains {
                red: 2.0,
                green: 1.0,
                blue: 1.5,
            }
            .apply(image)
        }),
        ("neutralize background", shifted, |image| {
            NeutralizeBg.apply(image)
        }),
        ("scnr", None, |image| Scnr::default().apply(image)),
    ];
    for (name, expected, op) in ops {
        let before = frame();
        let mut after = frame();
        op(&mut after).unwrap();
        assert_ne!(
            (0..3)
                .map(|channel| after.channel(channel).pixels().to_vec())
                .collect::<Vec<_>>(),
            (0..3)
                .map(|channel| before.channel(channel).pixels().to_vec())
                .collect::<Vec<_>>(),
            "{name} left the samples as they were"
        );
        assert_eq!(after.metadata.derived.quantization_sigma(), None, "{name}");
        assert_eq!(after.metadata.derived.mosaic_noise(), None, "{name}");
        assert_eq!(
            after.metadata.electrons_per_unit(),
            expected.as_ref().map(|_| 131_070.0),
            "{name}"
        );
        assert_eq!(after.metadata.derived.domain(), expected.as_ref(), "{name}");
    }
}

/// Every op that owns a `validate`, at each bound its config can break, so an op added without the
/// `self.validate()?` prologue fails here rather than panicking in its kernel. Where an op skips
/// its work at a zero strength or amount, the row sets that zero too, so validation runs before
/// the shortcut.
#[test]
fn every_op_apply_rejects_an_invalid_config() {
    fn rejects(field: &str, apply: impl Fn(&mut LinearImage) -> Result<(), OpError>) {
        let mut image = mono_image(USize2::new(4, 4), vec![0.0; 16]);
        let error = apply(&mut image).unwrap_err();
        assert!(
            matches!(&error, OpError::Config(invalid) if invalid.field == field),
            "expected a config error on {field}, got {error:?}"
        );
    }

    for degree in [0, 7] {
        rejects("background extraction degree", |image| {
            ExtractBg {
                degree,
                ..Default::default()
            }
            .apply(image)
        });
    }
    for (field, gains) in [
        ("color balance red", [0.0, 1.0, 1.0]),
        ("color balance green", [1.0, -1.0, 1.0]),
        ("color balance blue", [1.0, 1.0, f32::NAN]),
    ] {
        rejects(field, |image| {
            let [red, green, blue] = gains;
            ColorBalance::Gains { red, green, blue }.apply(image)
        });
    }
    rejects("SCNR strength", |image| {
        Scnr::additive_mask(1.5).apply(image)
    });
    rejects("denoise strength", |image| {
        Denoise {
            strength: 1.5,
            ..Default::default()
        }
        .apply(image)
    });
    rejects("denoise k", |image| {
        Denoise {
            k: 0.0,
            strength: 0.0,
            ..Default::default()
        }
        .apply(image)
    });
    rejects("hdr amount", |image| {
        Hdr {
            amount: 1.5,
            ..Default::default()
        }
        .apply(image)
    });
    rejects("hdr scales", |image| {
        Hdr {
            scales: 0,
            amount: 0.0,
        }
        .apply(image)
    });
    rejects("local contrast tiles", |image| {
        LocalContrast {
            tiles: 0,
            strength: 0.0,
            ..Default::default()
        }
        .apply(image)
    });
    rejects("local contrast clip_limit", |image| {
        LocalContrast {
            clip_limit: 0.5,
            strength: 0.0,
            ..Default::default()
        }
        .apply(image)
    });
    rejects("asinh beta", |image| {
        Stretch {
            method: StretchMethod::Asinh {
                black_point: 0.0,
                beta: 0.0,
            },
            color: ColorMode::ColorPreserving,
        }
        .apply(image)
    });
    rejects("ghs d", |image| {
        Stretch {
            method: StretchMethod::Ghs {
                black_point: 0.0,
                d: -1.0,
                b: 0.0,
                sp: 0.5,
                lp: 0.0,
                hp: 1.0,
            },
            color: ColorMode::ColorPreserving,
        }
        .apply(image)
    });
}
