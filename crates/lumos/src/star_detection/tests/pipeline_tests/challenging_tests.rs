//! Star detection under difficult conditions: each test renders a hard forward-model field and
//! runs the whole detector, held to what its truth decides exactly (see [`PipelineCase::check`]).

use common::USize2;
use glam::Vec2;

use crate::internals::init_tracing;
use crate::internals::synthetic::bgs::{Gradient, NebulaConfig, Vignette};
use crate::internals::synthetic::camera::PsfModel;
use crate::internals::synthetic::scene::{BgField, StarPlacement};
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::tests::Scenario;
use crate::star_detection::tests::pipeline_tests::PipelineCase;

#[test]
fn crowded_cluster() {
    init_tracing();
    let frame = Scenario {
        star_count: 150,
        placement: StarPlacement::Cluster,
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_crowded_cluster",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 8,
    }
    .check();
}

#[test]
fn very_dense() {
    init_tracing();
    let frame = Scenario {
        star_count: 200,
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_very_dense",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 2,
    }
    .check();
}

/// A trailed light keeps its stars however long the trail.
#[test]
fn uniform_tracking_error() {
    init_tracing();
    for (eccentricity, label) in [
        (0.5, "challenging_uniform_tracking_50"),
        (0.7, "challenging_uniform_tracking_70"),
        (0.8, "challenging_uniform_tracking_80"),
    ] {
        let frame = Scenario {
            star_count: 30,
            psf: Some(PsfModel::Gaussian {
                fwhm: 4.0,
                eccentricity,
                angle: 0.5,
            }),
            ..Default::default()
        }
        .frame();
        PipelineCase {
            label,
            frame: &frame,
            config: &StarDetectionConfig::default(),
            min_decided: 7,
        }
        .check();
    }
}

#[test]
fn cosmic_rays() {
    init_tracing();
    let frame = Scenario {
        star_count: 25,
        cosmic_rays: 25,
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_cosmic_rays",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 6,
    }
    .check();
}

#[test]
fn bayer_pattern() {
    init_tracing();
    let frame = Scenario {
        star_count: 25,
        bayer: true,
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_bayer_pattern",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 9,
    }
    .check();
}

#[test]
fn saturated_stars() {
    init_tracing();
    // Bright sources clip at the well.
    let frame = Scenario {
        star_count: 30,
        flux: (8.0, 250.0),
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_saturated_stars",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 6,
    }
    .check();
}

#[test]
fn gradient_bg() {
    init_tracing();
    let frame = Scenario {
        star_count: 25,
        bg: BgField::Gradient(Gradient {
            start: 0.05,
            end: 0.25,
            angle: 0.3,
        }),
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_gradient_background",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 15,
    }
    .check();
}

#[test]
fn vignette_bg() {
    init_tracing();
    let frame = Scenario {
        size: USize2::new(512, 512),
        star_count: 60,
        bg: BgField::Vignette(Vignette {
            center: 0.2,
            edge: 0.05,
            falloff: 2.0,
        }),
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_vignette_background",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 21,
    }
    .check();
}

#[test]
fn nebula_bg() {
    init_tracing();
    let frame = Scenario {
        size: USize2::new(512, 512),
        star_count: 60,
        bg: BgField::Nebula(NebulaConfig {
            center: Vec2::splat(0.5),
            radius: 0.35,
            amplitude: 0.15,
            falloff: 2.0,
            aspect_ratio: 1.3,
            angle: 0.5,
        }),
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_nebula_background",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 20,
    }
    .check();
}

#[test]
fn edge_stars() {
    init_tracing();
    let frame = Scenario {
        star_count: 30,
        placement: StarPlacement::Uniform { margin: 5.0 },
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_edge_stars",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 14,
    }
    .check();
}

#[test]
fn faint_in_noise() {
    init_tracing();
    // Faint stars over a shallow, noisy sensor.
    let frame = Scenario {
        star_count: 20,
        flux: (1.5, 6.0),
        full_well_e: 5_000.0,
        bg: BgField::Uniform { level: 0.15 },
        ..Default::default()
    }
    .frame();
    let mut extraction_config = StarDetectionConfig::default();
    extraction_config.filter.min_snr = 3.0;
    extraction_config.extraction.sigma_threshold = 2.5;
    PipelineCase {
        label: "challenging_faint_in_noise",
        frame: &frame,
        config: &extraction_config,
        min_decided: 13,
    }
    .check();
}

#[test]
fn very_low_snr() {
    init_tracing();
    let frame = Scenario {
        size: USize2::new(512, 512),
        // Three stars in ten are bright enough to be decided.
        star_count: 100,
        fwhm: 4.0,
        flux: (1.0, 6.0),
        full_well_e: 2_000.0,
        read_noise_e: 20.0,
        bg: BgField::Uniform { level: 0.15 },
        ..Default::default()
    }
    .frame();
    let mut extraction_config = StarDetectionConfig::default();
    extraction_config.filter.min_snr = 2.5;
    // At 2σ no star stands alone: the image must lie 2σ under the threshold around it.
    extraction_config.extraction.sigma_threshold = 2.5;
    PipelineCase {
        label: "challenging_very_low_snr",
        frame: &frame,
        config: &extraction_config,
        min_decided: 13,
    }
    .check();
}

#[test]
fn combined_challenges() {
    init_tracing();
    // Cluster, elliptical PSF, cosmic rays, saturated stars and a gradient sky.
    let frame = Scenario {
        star_count: 50,
        flux: (7.0, 200.0),
        placement: StarPlacement::Cluster,
        psf: Some(PsfModel::Gaussian {
            fwhm: 4.0,
            eccentricity: 0.4,
            angle: 0.3,
        }),
        bg: BgField::Gradient(Gradient {
            start: 0.08,
            end: 0.18,
            angle: 0.5,
        }),
        cosmic_rays: 20,
        read_noise_e: 6.0,
        ..Default::default()
    }
    .frame();
    PipelineCase {
        label: "challenging_combined_challenges",
        frame: &frame,
        config: &StarDetectionConfig::default(),
        min_decided: 5,
    }
    .check();
}
