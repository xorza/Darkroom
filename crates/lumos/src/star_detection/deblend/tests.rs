//! Tests of the shared component data, and comparisons of `local_maxima` with
//! `multi_threshold`.

use glam::{USizeVec2, Vec2};

use crate::internals::synthetic::star_profiles::{StarProfile, SyntheticStar};
use crate::star_detection::deblend::component::Component;
use crate::star_detection::deblend::deblend_buffers::DeblendBuffers;
use crate::star_detection::deblend::local_maxima::LocalMaximaParams;
use crate::star_detection::deblend::region::Region;
use crate::star_detection::deblend::test_internals::{
    Ladder, TestComponent, deblend_multi_threshold_test, make_test_component,
};
use crate::star_detection::star_detection_config::extraction_config::{Deblend, ExtractionConfig};
use common::USize2;

/// [`LocalMaximaParams::deblend`] at the default config's separation and relative height, into a
/// fresh list.
fn local_maxima_regions(component: &Component<'_>) -> Vec<Region> {
    let config = ExtractionConfig::default();
    let Deblend::LocalMaxima {
        min_relative_height,
    } = config.deblend
    else {
        unreachable!("the default deblends by local maxima")
    };
    let mut regions = Vec::new();
    LocalMaximaParams {
        min_separation: config.deblend_min_separation,
        min_relative_height,
    }
    .deblend(component, &mut DeblendBuffers::default(), &mut regions);
    regions
}

/// Both deblenders give each star of a component its own region, peaked at its centre and the
/// brightest first, and their areas are the component's. Stars of one brightness take one area
/// each.
#[test]
fn both_deblenders_find_each_star() {
    let wide = USize2::new(150, 100);
    let square = USize2::new(100, 100);
    for (size, sigma, stars) in [
        (square, 3.0, &[(50, 50, 1.0)][..]),
        (square, 2.5, &[(30, 50, 1.0), (70, 50, 0.8)]),
        (square, 2.5, &[(30, 50, 1.0), (70, 50, 1.0)]),
        (wide, 2.5, &[(30, 50, 1.0), (75, 50, 0.9), (120, 50, 0.8)]),
        (square, 2.5, &[(50, 30, 1.0), (50, 70, 0.8)]),
        (square, 2.5, &[(30, 30, 1.0), (70, 70, 0.8)]),
    ] {
        let rendered: Vec<SyntheticStar> = stars
            .iter()
            .map(|&(x, y, amplitude)| {
                let centre = USizeVec2::new(x, y).as_vec2();
                SyntheticStar::new(centre, amplitude, StarProfile::gaussian(sigma))
            })
            .collect();
        let TestComponent {
            pixels,
            labels,
            data,
        } = make_test_component(size, &rendered);
        let component = Component::new(&data, &pixels, &labels);
        let expected: Vec<USizeVec2> = stars
            .iter()
            .map(|&(x, y, _)| USizeVec2::new(x, y))
            .collect();
        for (name, regions) in [
            ("local maxima", local_maxima_regions(&component)),
            (
                "multi-threshold",
                deblend_multi_threshold_test(&component, Ladder::STANDARD),
            ),
        ] {
            let peaks: Vec<USizeVec2> = regions.iter().map(|region| region.peak).collect();
            assert_eq!(peaks, expected, "{name}: {stars:?}");
            let areas: Vec<usize> = regions.iter().map(|region| region.area).collect();
            assert_eq!(areas.iter().sum::<usize>(), data.area, "{name}: {stars:?}");
            if stars.iter().all(|&(_, _, amplitude)| amplitude == 1.0) {
                assert!(
                    areas.iter().all(|&area| area == areas[0]),
                    "{name}: {areas:?}"
                );
            }
        }
    }
}

#[test]
fn iter_pixels_count() {
    let TestComponent {
        pixels,
        labels,
        data,
    } = make_test_component(
        USize2::new(100, 100),
        &[SyntheticStar::new(
            Vec2::new(50.0, 50.0),
            1.0,
            StarProfile::gaussian(3.0),
        )],
    );

    let iter_count = Component::new(&data, &pixels, &labels).pixels().count();
    assert_eq!(
        iter_count, data.area,
        "iter_pixels should yield exactly area pixels"
    );
}
