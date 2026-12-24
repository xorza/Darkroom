//! Warps through the public entry: where every model reads its source, the quality order of the
//! kernels on a star field, and the quality maps at the border.

use common::Buffer2;
use common::Libm;
use glam::{DVec2, USizeVec2};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::image::linear_image::LinearImage;
use crate::internals::synthetic::distortion::RadialField;
use crate::internals::synthetic::fixtures::star_field;
use crate::internals::synthetic::metrics;
use crate::registration::resample::warp_config::{InterpolationMethod, Ringing, WarpConfig};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use common::USize2;

/// Moves the image content by `transform` (stars move by T); the plane warp maps output→input, so
/// it is handed T⁻¹.
fn warp_with(input: &Buffer2<f32>, transform: &Transform, params: WarpConfig) -> Buffer2<f32> {
    params.warp_plane(input, &WarpTransform::from(transform.inverse()))
}

/// Peak signal-to-noise ratio between two images of peak `max_val`, in dB; infinite for equal ones.
fn compute_psnr(a: &[f32], b: &[f32], max_val: f32) -> f64 {
    20.0 * (f64::from(max_val) / metrics::rms_diff(a, b)).libm_log10()
}

/// A warp reads its source where its model puts each pixel, for every linear part and a SIP
/// correction under one: bilinear reproduces the plane `f(x, y) = 10 + 2x + 3y`, so output pixel
/// `p` holds `f(warp(p))` wherever that lies on the source. No warp here shrinks its source, whose
/// kernel would stretch.
///
/// The plane is at most 325. The four taps' sum and its normalization round by `2·16·ε·325`, and
/// the fraction narrowed to an f32 by `2⁻²⁵` on slopes of 2 and 3: 1.24e-3 in all.
#[test]
fn a_warp_reads_a_plane_where_its_model_puts_it() {
    let size = USize2::new(64, 64);
    let plane = |p: DVec2| 10.0 + 2.0 * p.x + 3.0 * p.y;
    let image = LinearImage::from_interleaved(
        PlanarDesc::new(size, ChannelLayout::Mono),
        (0..size.pixel_count())
            .map(|idx| plane(size.point_of(idx).as_dvec2()) as f32)
            .collect(),
    );
    let config = WarpConfig {
        ringing: Ringing::Kept,
        ..WarpConfig::with_method(InterpolationMethod::Bilinear)
    };
    let tolerance = 2.0 * 16.0 * f64::from(f32::EPSILON) * 325.0 + 5.0 * 2f64.libm_powi(-25);
    let similarity = Transform::similarity(DVec2::new(2.5, -1.25), 0.05, 0.95);
    let pincushion = RadialField::new(DVec2::splat(32.0), -2e-5).correction();
    let warps = [
        WarpTransform::from(Transform::translation(DVec2::new(5.25, -3.5))),
        WarpTransform::from(Transform::euclidean(DVec2::new(4.0, -2.5), 0.06)),
        WarpTransform::from(similarity),
        WarpTransform::from(Transform::affine([0.96, -0.05, 2.0, 0.04, 0.95, 1.5])),
        WarpTransform::from(Transform::homography([
            0.95, 0.02, -0.5, -0.01, 0.94, 1.0, 1e-4, -2e-4,
        ])),
        WarpTransform::with_sip(similarity, pincushion),
    ];
    for warp in warps {
        let warped = config.warp(&image, &warp).image;
        let (mut checked, mut bent_px) = (0, 0.0f64);
        for idx in 0..size.pixel_count() {
            let p = size.point_of(idx).as_dvec2();
            let q = warp.apply(p);
            if q.min_element() < 0.0 || q.max_element() > 63.0 {
                continue;
            }
            let read = f64::from(warped.channel(0)[idx]);
            assert!(
                (read - plane(q)).abs() <= tolerance,
                "{warp:?} at {p}: {read} against {}",
                plane(q)
            );
            checked += 1;
            bent_px = bent_px.max((plane(q) - plane(warp.linear().apply(p))).abs());
        }
        assert!(checked > 1000, "{warp:?}: {checked}");
        assert_eq!(bent_px > 0.1, warp.sip().is_some(), "{warp:?}: {bent_px}");
    }
}

/// A wider kernel restores a sub-pixel roundtrip better: bilinear below Catmull-Rom, and each
/// Lanczos order below the next. Catmull-Rom and Lanczos-2 share a 4-tap window and land within a
/// fraction of a dB, so they are not ordered. The kernels are compared as linear filters, without
/// the ringing floor, which beside a star lifts the most from the widest kernel.
#[test]
fn interpolation_quality_ordering() {
    let ref_buf = star_field(USize2::new(256, 256), 30, 77777)
        .image
        .channel(0)
        .clone();
    let forward = Transform::similarity(DVec2::new(3.7, -2.3), 1.0_f64.to_radians(), 1.01);
    let inverse = forward.inverse();
    let psnr = |method| {
        let params = WarpConfig {
            ringing: Ringing::Kept,
            ..WarpConfig::with_method(method)
        };
        let restored = warp_with(&warp_with(&ref_buf, &forward, params), &inverse, params);
        let central = extract_central_region(&ref_buf, &restored, 50);
        compute_psnr(&central.a, &central.b, 1.0)
    };
    for pair in [
        [InterpolationMethod::Bilinear, InterpolationMethod::Bicubic],
        [InterpolationMethod::Lanczos2, InterpolationMethod::Lanczos3],
        [InterpolationMethod::Lanczos3, InterpolationMethod::Lanczos4],
    ] {
        let [narrow, wide] = pair.map(psnr);
        assert!(
            narrow < wide,
            "{:?} at {narrow:.2} dB is not below {:?} at {wide:.2} dB",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn warp_preserves_output_metadata() {
    use imaginarium::ChannelLayout;

    use crate::image::metadata::derived_facts::DerivedFacts;
    use crate::image::metadata::image_metadata::ImageMetadata;
    use crate::image::metadata::observation_header::ObservationHeader;

    let pixels = star_field(USize2::new(256, 256), 30, 11111)
        .image
        .channel(0)
        .clone();
    let width = pixels.width();
    let height = pixels.height();
    let mut image = LinearImage::from_interleaved(
        PlanarDesc::new((width, height), ChannelLayout::Mono),
        pixels.into_vec(),
    );
    image.metadata = ImageMetadata {
        header: ObservationHeader {
            object: Some("M42".to_string()),
            exposure_time: Some(120.0),
            ..Default::default()
        },
        derived: DerivedFacts::default(),
    };

    let transform = Transform::translation(DVec2::new(5.0, 5.0));
    let warp_config = WarpConfig {
        method: InterpolationMethod::Bilinear,
        ..Default::default()
    };
    let warped = warp_config
        .warp(&image, &WarpTransform::from(transform))
        .image;

    // The input's metadata is carried into the output (warp only produces new pixel data).
    assert_eq!(warped.metadata.header.object, Some("M42".to_string()));
    assert_eq!(warped.metadata.header.exposure_time, Some(120.0));
}

#[derive(Debug)]
struct CentralRegions {
    a: Vec<f32>,
    b: Vec<f32>,
}

fn extract_central_region(a: &Buffer2<f32>, b: &Buffer2<f32>, margin: usize) -> CentralRegions {
    let size = a.size();
    debug_assert_eq!(size, b.size(), "two images of one size");
    let inner_width = size.width - 2 * margin;
    let inner_height = size.height - 2 * margin;

    let mut central_a = Vec::with_capacity(inner_width * inner_height);
    let mut central_b = Vec::with_capacity(inner_width * inner_height);

    for y in margin..(size.height - margin) {
        for x in margin..(size.width - margin) {
            let idx = size.idx_of(USizeVec2::new(x, y));
            central_a.push(a[idx]);
            central_b.push(b[idx]);
        }
    }

    CentralRegions {
        a: central_a,
        b: central_b,
    }
}

/// `warp` emits independent geometric support and interpolation-confidence maps and renormalizes
/// partially-covered bilinear border pixels back to the in-bounds average.
#[test]
fn warp_emits_coverage_and_renormalizes_bilinear_border() {
    // Constant image so any darkening is unambiguous.
    const V: f32 = 0.5;
    let size = USize2::new(16usize, 8usize);
    let image = LinearImage::from_interleaved(
        PlanarDesc::new((size.width, size.height), ChannelLayout::Mono),
        vec![V; size.pixel_count()],
    );

    // output(x,y) samples source (x + 2.5, y): columns 0..=12 are fully in bounds, column 13 is
    // half-covered (its right bilinear tap is off the edge), columns 14..=15 fall outside.
    let transform = Transform::translation(DVec2::new(2.5, 0.0));
    let config = WarpConfig {
        method: InterpolationMethod::Bilinear,
        ..Default::default()
    };

    let result = config.warp(&image, &WarpTransform::from(transform));
    let cov = result.coverage.pixels();
    let confidence = result.confidence.pixels();
    let val = result.image.channel(0).pixels();
    let at = |x: usize, y: usize| size.idx_of(USizeVec2::new(x, y));

    // Every row shares the column pattern. Two equal x taps have confidence 1²/(0.5² + 0.5²) = 2
    // and one surviving tap 0.5²/0.5² = 1; a covered pixel, column 13 too, is renormalized back to
    // V, not darkened to 0.5·V. All dyadic, so exact.
    for y in 0..size.height {
        for x in 0..size.width {
            let expected = match x {
                0..=12 => (1.0, 2.0, V),
                13 => (0.5, 1.0, V),
                _ => (0.0, 0.0, 0.0),
            };
            assert_eq!(
                (cov[at(x, y)], confidence[at(x, y)], val[at(x, y)]),
                expected,
                "({x}, {y}): coverage, confidence, value"
            );
        }
    }
}
