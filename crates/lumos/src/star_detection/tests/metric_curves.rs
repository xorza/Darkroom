//! Detection-quality metric curves on forward-model fields.
//!
//! The two ends of the detector's response: on a bright field it finds the stars and little else,
//! and on a field with no source next to nothing.

use crate::internals::synthetic::camera::Camera;
use crate::internals::synthetic::metrics::score_detection;
use crate::internals::synthetic::observe::{Observation, render};
use crate::internals::synthetic::scene::{BgField, Scene};
use crate::star_detection::star_detector::StarDetector;
use crate::star_detection::tests::{
    MATCH_RADIUS, Scenario, detected_poss, synthetic_config, truth_poss,
};
use common::USize2;

#[test]
fn completeness_and_reliability_high_for_bright_field() {
    let frame = Scenario {
        star_count: 20,
        flux: (8.0, 14.0),
        ..Default::default()
    }
    .frame();
    let score = score_detection(
        &truth_poss(&frame),
        &detected_poss(&frame, &synthetic_config()),
        MATCH_RADIUS,
    );
    assert!(
        score.completeness() >= 0.95,
        "completeness {:.3} should be ≥ 0.95 ({}/{} found)",
        score.completeness(),
        score.matched,
        score.truth_count
    );
    assert!(
        score.reliability() >= 0.95,
        "reliability {:.3} should be ≥ 0.95 ({} detections)",
        score.reliability(),
        score.recovered_count
    );
}

#[test]
fn negligible_false_positives_on_source_free_noise() {
    let scene = Scene {
        size: USize2::new(256, 256),
        sources: vec![],
        bg: BgField::Uniform { level: 0.1 },
    };
    let total: usize = (1u64..=4)
        .map(|seed| {
            let frame = render(
                &scene,
                &Camera::realistic(4.0),
                &Observation::reference(seed),
            );
            StarDetector::new(synthetic_config())
                .detect(&frame.image)
                .stars
                .len()
        })
        .sum();
    assert!(total < 2, "{total} detections over 4 seeds");
}
