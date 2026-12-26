#[cfg(feature = "real-data")]
mod real_data;
mod synthetic;

use std::io::{self, Cursor};

use common::{CancelToken, TempDir, USize2, fs};
use fits_well::image::SampleType;
use imaginarium::{
    ChannelLayout, ColorFormat, InterleavedDesc, InterleavedImage, JpegQuality, PlanarDesc,
    RasterFormat,
};

use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::image_provenance::{ColorProvenance, ImageProvenance};
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::internals::assertions::assert_close;
use crate::io::allocation::Unallocatable;
use crate::io::decode_config::DecodeConfig;
use crate::io::decoder::Decoder;
use crate::io::decoder::cfa_decoder::CfaDecoder;
use crate::io::decoder::linear_decoder::LinearDecoder;
use crate::io::error::{
    ImageError, LoadError, RasterLoadError, ScaleRefusal, ScientificRefusal, WriteError,
};
use crate::io::load_ctx::LoadCtx;
use crate::io::null_policy::{NullPolicy, NullSamples};
use crate::io::raster;
use crate::io::sample_scale::FloatScale;
use glam::USizeVec2;

/// A file that is not there is one that cannot be read, whichever decoder its name picks.
#[test]
fn a_missing_file_is_an_io_error() {
    let dir = TempDir::new("lumos-missing-file");
    for name in ["none.fits", "none.tiff", "none.dng"] {
        let error = LoadCtx::default().preview(dir.join(name)).unwrap_err();
        assert!(
            matches!(&error.kind, LoadError::Io(source) if source.kind() == io::ErrorKind::NotFound),
            "{name}: {error:?}"
        );
    }
}

#[test]
fn load_full_example_fits() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test_resources/full_example.fits"
    );
    let image = LoadCtx::default().linear(path).unwrap();

    assert_eq!(image.width(), 100);
    assert_eq!(image.height(), 100);
    assert_eq!(image.channel_count(), 1);
    assert!(image.is_mono());
    assert_eq!(image.pixel_count(), 10000);
    assert_eq!(image.metadata.header.sample_type, Some(SampleType::I32));

    // BITPIX = 32 with BSCALE = 1, so the samples were divided by the declared span 2³² − 1,
    // exact in f64, and the domain carries that span back so the physical ADU value stays
    // recoverable. The sample is that quotient narrowed once.
    let physical_scale = image.metadata.derived.domain().unwrap().scale;
    assert_eq!(physical_scale, 4_294_967_295.0);
    let pixel = image.channel(0)[image.desc().size().idx_of(USizeVec2::new(5, 20))];
    assert_eq!(pixel, (152.0 / 4_294_967_295.0_f64) as f32);
    assert_close!(f64::from(pixel) * physical_scale, 152.0, 1e-5, "{pixel}");

    let interleaved = image.to_interleaved_samples();
    assert_eq!(
        interleaved.desc(),
        InterleavedDesc::new(USize2::new(100, 100), ColorFormat::MONO_F32)
    );
    assert_eq!(
        interleaved.bytes(),
        bytemuck::cast_slice::<f32, u8>(image.channel(0).pixels())
    );

    assert!(image.metadata.header.filter.is_none());
    assert!(image.metadata.header.gain.is_none());
    assert!(image.metadata.header.ccd_temp.is_none());
    assert!(image.metadata.header.image_type.is_none());
}

/// A TIFF written of an image reloads with the same size and the same f32 samples, mono and
/// color.
#[test]
fn saved_tiff_round_trips_its_samples() {
    for (name, image) in [
        (
            "mono.tiff",
            LinearImage::from_interleaved(
                PlanarDesc::new((2, 2), ChannelLayout::Mono),
                vec![0.1, 0.2, 0.3, 0.4],
            ),
        ),
        (
            "rgb.tiff",
            LinearImage::from_interleaved(
                PlanarDesc::new((2, 2), ChannelLayout::Rgb),
                vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.25],
            ),
        ),
    ] {
        let loaded = raster::linear(
            tiff(&image.to_interleaved_samples()),
            RasterFormat::Tiff,
            &LoadCtx::default(),
        )
        .unwrap();
        assert_eq!(loaded.desc(), image.desc(), "{name}");
        for channel in 0..image.channel_count() {
            assert_eq!(
                loaded.channel(channel).pixels(),
                image.channel(channel).pixels(),
                "{name} channel {channel}"
            );
        }
    }
}

/// A float TIFF's NaN is a null like a FITS one: the default policy fills it with the median of
/// the finite samples (0.5) and flags it `NO_DATA`, and `Reject` refuses the load. A preview does
/// the same: of 1, NaN, 3 and an infinity it fills two with a value that is finite.
#[test]
fn a_float_tiffs_nulls_follow_the_load_policy() {
    let samples = vec![0.25f32, f32::NAN, 0.5, 0.75];
    let image = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(2, 2), ColorFormat::MONO_F32),
        bytemuck::cast_slice(&samples).to_vec(),
    )
    .unwrap();
    let masked = raster::linear(tiff(&image), RasterFormat::Tiff, &LoadCtx::default()).unwrap();
    assert_eq!(masked.channel(0).pixels(), &[0.25, 0.5, 0.5, 0.75]);
    let flags = masked.flags().unwrap();
    assert_eq!(flags.at(1), QualityFlags::NO_DATA);
    assert_eq!(flags.count(QualityFlags::NO_DATA), 1);

    let strict = LoadCtx::new(
        DecodeConfig {
            nulls: NullPolicy::Reject,
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let refused = raster::linear(tiff(&image), RasterFormat::Tiff, &strict).unwrap_err();
    assert!(
        matches!(
            refused,
            RasterLoadError::NullSamples(NullSamples {
                count: 1,
                first_idx: 1,
            })
        ),
        "{refused:?}"
    );

    let samples = [1.0f32, f32::NAN, 3.0, f32::INFINITY];
    let image = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(2, 2), ColorFormat::MONO_F32),
        bytemuck::cast_slice(&samples).to_vec(),
    )
    .unwrap();
    let ctx = LoadCtx::default();
    let preview = raster::preview(tiff(&image), RasterFormat::Tiff, &ctx).unwrap();
    assert!(preview.channel(0).iter().all(|sample| sample.is_finite()));
    assert_eq!(preview.flags().unwrap().bytes(), &[0, 1, 0, 1]);
    let linear = raster::linear(tiff(&image), RasterFormat::Tiff, &ctx).unwrap();
    assert_eq!(preview.channel(0), linear.channel(0));
    assert_eq!(
        preview.flags().unwrap().bytes(),
        linear.flags().unwrap().bytes()
    );
    for refused in [
        raster::preview(tiff(&image), RasterFormat::Tiff, &strict),
        raster::linear(tiff(&image), RasterFormat::Tiff, &strict),
    ] {
        assert!(matches!(
            refused,
            Err(RasterLoadError::NullSamples(NullSamples {
                count: 2,
                first_idx: 1,
            }))
        ));
    }
}

/// A float TIFF takes its scale as a float FITS does. Samples of 500 and 65535 are no normalized
/// image's: refused with no scale said, and divided by one of 65535, which the domain declares. One
/// of 0.25 and 1 loads as it stands, and a full scale gives it its unit. A preview is by the same
/// rule.
#[test]
fn a_float_tiff_in_adu_takes_a_declared_scale() {
    let file = |samples: [f32; 2]| {
        let image = InterleavedImage::new_with_data(
            InterleavedDesc::new(USize2::new(2, 1), ColorFormat::MONO_F32),
            bytemuck::cast_slice(&samples).to_vec(),
        )
        .unwrap();
        tiff(&image)
    };
    let declared = SampleDomain {
        scale: 65_535.0,
        origin: ScaleOrigin::Declared,
        pedestal: Pedestal::Unknown,
        unit: None,
    };
    let assumed = SampleDomain {
        scale: 1.0,
        origin: ScaleOrigin::Assumed,
        ..declared.clone()
    };
    let full_scale = FloatScale::FullScale(65_535.0);
    for load in [raster::linear, raster::preview] {
        let load = |samples, float_scale| {
            let decode = DecodeConfig {
                float_scale,
                ..DecodeConfig::default()
            };
            load(
                file(samples),
                RasterFormat::Tiff,
                &LoadCtx::new(decode, CancelToken::never()),
            )
        };
        let refused = load([500.0, 65_535.0], FloatScale::Auto).unwrap_err();
        assert!(
            matches!(
                refused,
                RasterLoadError::Scale(ScaleRefusal::Undeclared { maximum: 65_535.0 })
            ),
            "{refused:?}"
        );
        for (samples, scale, expected, domain) in [
            (
                [500.0, 65_535.0],
                full_scale,
                [(500.0f64 / 65_535.0) as f32, 1.0],
                &declared,
            ),
            ([0.25, 1.0], FloatScale::Auto, [0.25, 1.0], &assumed),
            ([0.25, 1.0], full_scale, [0.25, 1.0], &declared),
        ] {
            let image = load(samples, scale).unwrap();
            assert_eq!(image.channel(0).pixels(), expected, "{scale:?}");
            assert_eq!(image.metadata.derived.domain(), Some(domain), "{scale:?}");
        }
    }
}

/// A TIFF of a few bytes that states 2³⁰ × 2³⁰ mono `u8` pixels fails its load, one case whichever
/// decoder met it, and does not stop the process: 2⁶⁰ bytes are more than any system gives.
#[test]
fn a_raster_the_system_has_no_memory_for_fails_its_load() {
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    let entries: [(u16, u16, u32); 8] = [
        (256, LONG, 1 << 30),
        (257, LONG, 1 << 30),
        (258, SHORT, 8),
        (259, SHORT, 1),
        (262, SHORT, 1),
        (273, LONG, 0),
        (278, LONG, 1 << 30),
        (279, LONG, 1),
    ];
    let mut file = b"II*\0\x08\0\0\0".to_vec();
    file.extend((entries.len() as u16).to_le_bytes());
    for (tag, kind, value) in entries {
        file.extend(tag.to_le_bytes());
        file.extend(kind.to_le_bytes());
        file.extend(1_u32.to_le_bytes());
        file.extend(value.to_le_bytes());
    }
    file.extend([0; 4]);

    let dir = TempDir::new("lumos-io-huge");
    let path = dir.join("huge.tiff");
    fs::write(&path, &file).unwrap();
    let error = LoadCtx::default().preview(&path).unwrap_err();
    assert_eq!(error.path, path);
    assert!(
        matches!(
            error.kind,
            LoadError::Unallocatable(Unallocatable { stated }) if stated == 1 << 60
        ),
        "{error:?}"
    );
}

fn tiff(image: &InterleavedImage) -> Cursor<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    RasterFormat::Tiff
        .encode(image, JpegQuality::default(), &mut bytes)
        .unwrap();
    bytes.set_position(0);
    bytes
}

#[test]
fn product_constructors_separate_linear_science_from_preview_rasters() {
    let dir = TempDir::new("lumos-io-image");
    let float_path = dir.join("linear_float.tiff");
    let float_pixels = vec![-0.25f32, 0.5, 1.25, 3.0];
    let float_image = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(2, 2), ColorFormat::MONO_F32),
        bytemuck::cast_slice(&float_pixels).to_vec(),
    )
    .unwrap();
    raster::write_image(&float_path, &float_image).unwrap();

    let scientific = LoadCtx::default().linear(&float_path).unwrap();
    assert_eq!(scientific.channel(0).pixels(), float_pixels);
    let preview = LoadCtx::default().preview(&float_path).unwrap();
    assert!(preview.is_mono());
    assert_eq!(preview.channel(0).pixels(), float_pixels);

    let integer_tiff = dir.join("integer.tiff");
    let png = dir.join("display.png");
    let jpeg = dir.join("lossy.jpg");
    let integer_image = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(2, 2), ColorFormat::MONO_U8),
        vec![0, 64, 128, 255],
    )
    .unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    let cancelled = LoadCtx::new(DecodeConfig::default(), cancel);
    for (path, refusal) in [
        (&integer_tiff, ScientificRefusal::IntegerRaster),
        (
            &png,
            ScientificRefusal::PreviewOnlyRaster {
                format: RasterFormat::Png,
            },
        ),
        (
            &jpeg,
            ScientificRefusal::PreviewOnlyRaster {
                format: RasterFormat::Jpeg,
            },
        ),
    ] {
        raster::write_image(path, &integer_image).unwrap();
        let ctx = LoadCtx::default();
        for (error, refusal) in [
            (ctx.linear(path).unwrap_err(), refusal),
            (ctx.cfa(path).unwrap_err(), ScientificRefusal::RasterCfa),
        ] {
            assert!(
                matches!(&error, ImageError { kind: LoadError::Refused(reason), .. } if *reason == refusal),
                "{path:?}: {error:?}"
            );
        }
        assert!(CfaDecoder::peek(path, &ctx).is_none());
        assert!(LinearDecoder::peek(path, &ctx).is_none());
        for error in [
            cancelled.linear(path).unwrap_err(),
            cancelled.cfa(path).unwrap_err(),
        ] {
            assert!(
                matches!(error.kind, LoadError::Cancelled),
                "{path:?}: {error:?}"
            );
        }
        ctx.preview(path).unwrap();
    }

    let alpha_path = dir.join("alpha.tiff");
    let alpha_pixels = vec![1.0f32, 0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0];
    let alpha_image = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(2, 1), ColorFormat::RGBA_F32),
        bytemuck::cast_slice(&alpha_pixels).to_vec(),
    )
    .unwrap();
    raster::write_image(&alpha_path, &alpha_image).unwrap();
    assert!(matches!(
        LoadCtx::default().linear(&alpha_path),
        Err(ImageError {
            kind: LoadError::Refused(ScientificRefusal::AlphaChannel),
            ..
        })
    ));
    let alpha_preview = LoadCtx::default().preview(&alpha_path).unwrap();
    assert!(matches!(
        alpha_preview.metadata.derived.provenance(),
        Some(ImageProvenance {
            color: ColorProvenance::UnmanagedRaster {
                alpha_dropped: true
            },
            ..
        })
    ));

    let nonexistent_raw = dir.join("nonexistent.dng");
    assert!(matches!(
        LoadCtx::default().linear(&nonexistent_raw),
        Err(ImageError {
            kind: LoadError::Refused(ScientificRefusal::CameraRaw),
            ..
        })
    ));
}

#[test]
fn save_invalid_extension() {
    let dir = TempDir::new("lumos-io-image");
    let image = LinearImage::from_interleaved(
        PlanarDesc::new((2, 2), ChannelLayout::Mono),
        vec![0.1, 0.2, 0.3, 0.4],
    );
    let output_path = dir.join("astro_save_invalid.xyz");

    let result = image.write_raster(&output_path);
    assert!(
        matches!(&result, Err(WriteError::RasterExtension { path }) if *path == output_path),
        "{result:?}"
    );
    assert!(!fs::exists(&output_path));
}
