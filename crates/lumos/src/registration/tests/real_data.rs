//! Registration of the bundled dataset's RAW light frames, detected and registered end to end.

use std::time::Instant;

use glam::DVec2;

use crate::internals::real_data::{LightPair, first_and_last_lights};
use crate::registration::registrar::Registrar;
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::resample::warp_config::WarpConfig;
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detector::StarDetector;

#[test]
fn register_two_lights() {
    let LightPair {
        first: img1,
        last: img2,
    } = first_and_last_lights();

    println!(
        "Image 1: {}x{} ({} ch)",
        img1.width(),
        img1.height(),
        img1.channel_count()
    );
    println!(
        "Image 2: {}x{} ({} ch)",
        img2.width(),
        img2.height(),
        img2.channel_count()
    );

    let star_config = StarDetectionConfig::precise_ground();
    let mut detector = StarDetector::new(star_config);

    let result1 = detector.detect(&img1);
    let result2 = detector.detect(&img2);

    println!("Stars in image 1: {}", result1.stars.len());
    println!("Stars in image 2: {}", result2.stars.len());

    assert!(
        result1.stars.len() >= 10,
        "Expected at least 10 stars in image 1, found {}",
        result1.stars.len()
    );
    assert!(
        result2.stars.len() >= 10,
        "Expected at least 10 stars in image 2, found {}",
        result2.stars.len()
    );

    let result = Registrar::new(RegistrationConfig::default())
        .register(&result1.stars, &result2.stars)
        .expect("Registration should succeed");

    println!("Registration result:");
    println!("  Matched stars: {}", result.matches().len());
    println!("  RMS error:     {:.4} pixels", result.rms_error_px());

    let t = result.warp().linear().translation_components();
    println!("  Translation:   ({:.2}, {:.2})", t.x, t.y);
    println!(
        "  Rotation:      {:.4} rad ({:.2} deg)",
        result.warp().linear().local_geometry(DVec2::ZERO).rotation,
        result
            .warp()
            .linear()
            .local_geometry(DVec2::ZERO)
            .rotation
            .to_degrees()
    );
    println!(
        "  Stretch:       {:?}",
        result.warp().linear().local_geometry(DVec2::ZERO).stretch
    );

    // The default model reads 1563 pairs at 0.3446 px.
    assert!(
        result.matches().len() > 1500,
        "{} pairs",
        result.matches().len()
    );
    assert!(result.rms_error_px() < 0.36, "{} px", result.rms_error_px());

    let warp_start = Instant::now();
    let warped = WarpConfig::default().warp(&img2, result.warp()).image;
    let warp_elapsed = warp_start.elapsed();

    println!(
        "\nWarp result: {}x{} image warped in {:.1} ms",
        warped.width(),
        warped.height(),
        warp_elapsed.as_secs_f64() * 1000.0
    );
}
