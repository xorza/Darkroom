//! Sub-pixel shift-recovery accuracy on forward-model frames.
//!
//! Registration and stacking depend on recovering sub-pixel translations between exposures. These
//! render a star field through the realistic [`Camera`], re-render it shifted by a known
//! [`Observation`] translation, and verify the detector's centroids recover that shift to the
//! noise of the stars.

use glam::DVec2;

use crate::internals::synthetic::camera::Camera;
use crate::internals::synthetic::metrics::{match_catalogs, score_detection};
use crate::internals::synthetic::observe::{Observation, render};
use crate::internals::synthetic::scene::{BgField, Scatter, Scene, StarPlacement};
use crate::registration::transform::Transform;
use crate::star_detection::tests::{MATCH_RADIUS, detected_poss, synthetic_config, truth_poss};
use common::USize2;

/// Median per-axis shift between two matched detection catalogs (`shifted − reference`); the
/// median over many stars averages down per-star centroid scatter.
fn median_shift(reference: &[DVec2], shifted: &[DVec2]) -> DVec2 {
    let pairs = match_catalogs(reference, shifted, MATCH_RADIUS);
    assert!(pairs.len() >= 10, "too few matched pairs: {}", pairs.len());
    let mut dx: Vec<f64> = pairs
        .iter()
        .map(|&(r, s)| shifted[s].x - reference[r].x)
        .collect();
    let mut dy: Vec<f64> = pairs
        .iter()
        .map(|&(r, s)| shifted[s].y - reference[r].y)
        .collect();
    dx.sort_by(|a, b| a.partial_cmp(b).unwrap());
    dy.sort_by(|a, b| a.partial_cmp(b).unwrap());
    DVec2::new(dx[dx.len() / 2], dy[dy.len() / 2])
}

/// The error of a recovered shift is the photon noise of 24 pairs. A star of flux 8, 4e5 electrons
/// in a 50 000 e well, over a sky of 5 000 e a pixel has a centroid σ of (σ_psf/√4e5)·√1.91 =
/// 0.0037 px at σ_psf = 4/2.3548 = 1.70, the second factor the sky's share; a pair's is √2 of it,
/// 0.0053, and the median of 24 pairs has 1.253·0.0053/√24 = 0.00136 px an axis. 0.01 px is five of
/// the two axes' length, 0.0019.
#[test]
fn subpixel_shift_recovered_across_offsets() {
    let scene = Scene::scatter(
        USize2::new(256, 256),
        Scatter {
            count: 24,
            flux: (8.0, 14.0),
            placement: StarPlacement::Uniform { margin: 16.0 },
            seed: 42,
        },
        BgField::Uniform { level: 0.1 },
    );
    let camera = Camera::realistic(4.0);
    let config = synthetic_config();

    let reference = render(&scene, &camera, &Observation::reference(3));
    let ref_det = detected_poss(&reference, &config);
    let comp = score_detection(&truth_poss(&reference), &ref_det, MATCH_RADIUS).completeness();
    assert!(comp >= 0.95, "reference completeness {comp:.3}");

    let shifts = [
        DVec2::new(0.15, 0.23),
        DVec2::new(0.1, 0.0),
        DVec2::new(0.0, 0.1),
        DVec2::new(0.25, 0.25),
        DVec2::new(0.33, 0.17),
        DVec2::new(0.5, 0.5),
        DVec2::new(-0.2, 0.3),
    ];
    for (i, shift) in shifts.into_iter().enumerate() {
        // Each shift renders with its own noise.
        let seed = 100 + i as u64;
        let shifted = Observation {
            transform: Transform::translation(shift),
            ..Observation::reference(seed)
        };
        let shifted_det = detected_poss(&render(&scene, &camera, &shifted), &config);
        let recovered = median_shift(&ref_det, &shifted_det);
        assert!(
            (recovered - shift).length() < 0.01,
            "shift {shift:?} recovered {recovered:?} (error {:.4})",
            (recovered - shift).length()
        );
    }
}
