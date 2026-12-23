use glam::DVec2;

use crate::star_detection::roundness::Roundness;
use crate::star_detection::star_detection_config::fwhm_config::FwhmMode;
use crate::star_detection::star_detector::stages::fwhm::*;

// FWHM estimation never reads position, so every fixture sits at the origin.

/// The fallback every case passes, distinct from the 3.0 the star fixtures are built around.
const FALLBACK: f32 = 4.0;

fn fwhm_config(min_stars: usize) -> FwhmConfig {
    FwhmConfig {
        mode: Some(FwhmMode::Auto { fallback: FALLBACK }),
        min_stars,
        ..Default::default()
    }
}

fn filter_config() -> FilterConfig {
    FilterConfig {
        eccentricity_floor: 0.8,
        ..Default::default()
    }
}

fn clean(n: usize, fwhm: f32) -> Vec<Star> {
    (0..n)
        .map(|_| Star::at(DVec2::ZERO).with_fwhm(fwhm))
        .collect()
}

fn nine_and(spoiled: Star) -> Vec<Star> {
    let mut stars = clean(9, 3.0);
    stars.push(spoiled);
    stars
}

/// Every outcome of `Estimator::estimate`, as the whole `FwhmSource` it returns.
///
/// The quality cases spoil a star with the same 3.0 FWHM as the rest, so only the quality filter
/// can remove it: `Estimated { 3.0, 9 }` with the filter, `{ 3.0, 10 }` without. A cluster of equal
/// widths takes the least σ of 0.02 in ln FWHM, so it keeps a factor of `e^0.06` = 1.062 either
/// way.
#[test]
fn estimate_over_every_case() {
    let base = Star::at(DVec2::ZERO);
    let cases: Vec<(&str, Vec<Star>, usize, FwhmSource)> = vec![
        // 4 < min_stars: the fallback, which no star produced.
        (
            "insufficient",
            clean(4, 3.0),
            5,
            FwhmSource::Configured(FALLBACK),
        ),
        // Every interval of seven spans to the 18.0s; the first is centred on 3.0, whose six stars
        // are the cluster.
        (
            "a cluster of fewer than the least count",
            {
                let mut stars = clean(6, 3.0);
                stars.extend(clean(4, 18.0));
                stars
            },
            7,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 6,
            },
        ),
        // 3.0·e^0.06 = 3.1855.
        (
            "inside three sigma",
            nine_and(base.with_fwhm(3.18)),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 10,
            },
        ),
        (
            "past three sigma",
            nine_and(base.with_fwhm(3.19)),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 9,
            },
        ),
        (
            "saturated",
            nine_and(base.with_saturated(true)),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 9,
            },
        ),
        (
            "low snr",
            nine_and(base.with_snr(5.0)),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 9,
            },
        ),
        (
            "eccentric",
            nine_and(base.with_eccentricity(0.9)),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 9,
            },
        ),
        (
            "cosmic ray",
            nine_and(base.with_sharpness(0.9)),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 9,
            },
        ),
        (
            "not round",
            nine_and(base.with_roundness(Roundness {
                ground: 1.1,
                sround: 0.0,
            })),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 9,
            },
        ),
        // On each quality bound exactly: kept.
        (
            "on every bound",
            nine_and(
                base.with_snr(10.0)
                    .with_eccentricity(0.8)
                    .with_sharpness(0.7)
                    .with_roundness(Roundness {
                        ground: 1.0,
                        sround: -1.0,
                    }),
            ),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 10,
            },
        ),
        // 0.2 and 25.0 lie outside [0.5, 20): with the range check 8 < 9 stars remain and the
        // fallback stands.
        (
            "implausible widths",
            {
                let mut stars = clean(8, 3.0);
                stars.push(base.with_fwhm(0.2));
                stars.push(base.with_fwhm(25.0));
                stars
            },
            9,
            FwhmSource::Configured(FALLBACK),
        ),
        (
            "outliers",
            {
                let mut stars = clean(10, 3.0);
                stars.push(base.with_fwhm(12.0));
                stars.push(base.with_fwhm(15.0));
                stars
            },
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 10,
            },
        ),
        (
            "uniform",
            clean(10, 4.5),
            5,
            FwhmSource::Estimated {
                fwhm: 4.5,
                stars_used: 10,
            },
        ),
        // The shortest interval of five is 3.0 3.0 3.0 3.1 3.1, centred on 3.0. The six widths up
        // to it lie 0.0690, 0.0339, 0.0339, 0, 0 and 0 below in ln, a MAD of 0.01695, and σ is
        // 1.4826·1.1895 of that, 0.02990: 3σ = 0.0897 reaches 2.8 and not 3.3, 0.0953 above.
        (
            "spread",
            [2.8, 3.0, 3.1, 3.2, 2.9, 3.3, 3.0, 3.1, 2.9, 3.0]
                .into_iter()
                .map(|fwhm| base.with_fwhm(fwhm))
                .collect(),
            5,
            FwhmSource::Estimated {
                fwhm: 3.0,
                stars_used: 9,
            },
        ),
        // Stars at 3.43, 3.465, 3.5, 3.535 and 3.57, twenty of each, under 150 knots evenly from 9
        // to 14: the median of all lies among the knots, and so does any interval of half of them.
        // A quarter, 63, fits the stars alone. The 60 widths up to the centre of 3.5 lie 0.0202,
        // 0.0101 and 0 below, a MAD of 0.0101, whose σ of 0.0151 is raised to 0.02: 3σ keeps all
        // hundred and no knot.
        (
            "knots outnumber the stars",
            (0..100u8)
                .map(|i| 3.5 + 0.035 * (f32::from(i % 5) - 2.0))
                .chain((0..150u8).map(|i| 9.0 + 5.0 * f32::from(i) / 149.0))
                .map(|fwhm| base.with_fwhm(fwhm))
                .collect(),
            5,
            FwhmSource::Estimated {
                fwhm: 3.5,
                stars_used: 100,
            },
        ),
        (
            "all rejected",
            (0..10).map(|_| base.with_saturated(true)).collect(),
            5,
            FwhmSource::Configured(FALLBACK),
        ),
    ];

    // One pair of scratch buffers for every case, as a detector keeps them.
    let (mut fwhms, mut deviations) = (Vec::new(), Vec::new());
    for (name, mut stars, min_stars, expected) in cases {
        assert_eq!(
            Estimator {
                fwhm: &fwhm_config(min_stars),
                filter: &filter_config(),
                fallback: FALLBACK,
            }
            .estimate(
                &mut stars,
                &mut ShapeScratch {
                    values: &mut fwhms,
                    deviations: &mut deviations,
                }
            ),
            expected,
            "{name}"
        );
    }
}
