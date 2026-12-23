//! The warp of a star: its flux, its sky and a flagged pixel beside it.

use common::{Buffer2, Libm, USize2};
use glam::{DVec2, USizeVec2};

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::internals::images::mono_image;
use crate::registration::resample::warp_config::{Ringing, WarpConfig};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;

const SIZE: USize2 = USize2::new(32, 32);
const CENTRE: DVec2 = DVec2::splat(16.0);

/// Sub-pixel shifts on a 4 × 4 grid.
fn phases() -> impl Iterator<Item = DVec2> {
    (0..16).map(|k| DVec2::new(f64::from(k % 4), f64::from(k / 4)) / 4.0 + 0.125)
}

/// A unit-peak Gaussian star of `fwhm` at [`CENTRE`], averaged over 5 × 5 points a pixel.
fn star(fwhm: f64) -> Buffer2<f32> {
    let inverse = 4.0 * 2f64.libm_ln() / (fwhm * fwhm);
    Buffer2::from_fn(SIZE, |at| {
        let corner = at.as_dvec2() - CENTRE;
        let sum: f64 = (0..25)
            .map(|k| {
                let p = corner + DVec2::new(f64::from(k % 5 - 2), f64::from(k / 5 - 2)) / 5.0;
                (-p.length_squared() * inverse).libm_exp()
            })
            .sum();
        (sum / 25.0) as f32
    })
}

fn image(pixels: &Buffer2<f32>, value: impl Fn(f32) -> f32) -> LinearImage {
    mono_image(SIZE, pixels.pixels().iter().map(|&f| value(f)).collect())
}

fn warp(image: &LinearImage, shift: DVec2, ringing: Ringing) -> Vec<f32> {
    let config = WarpConfig {
        ringing,
        ..WarpConfig::default()
    };
    let warped = config.warp(image, &WarpTransform::from(Transform::translation(shift)));
    warped.image.channel(0).pixels().to_vec()
}

/// The pixels whose whole window lies in the source at any shift under one pixel.
fn interior() -> impl Iterator<Item = usize> {
    (0..SIZE.pixel_count()).filter(|idx| {
        [idx % SIZE.width, idx / SIZE.width]
            .iter()
            .all(|at| (3..28).contains(at))
    })
}

/// `warp(a·f + b) = a·warp(f) + b`: the floored warp gives a star the same share of its flux at any
/// brightness over any sky. The star is sharp enough, FWHM 1.5 px, that the floor acts.
///
/// Each side's 36-tap sums round by `2·36·ε` of `Σ|L|/ΣL ≤ 2.4` times the largest value, `a + b`.
#[test]
fn a_floored_warp_is_linear_in_brightness_and_sky() {
    let star = star(1.5);
    let shift = DVec2::new(0.5, 0.25);
    let unit = warp(&image(&star, |f| f), shift, Ringing::Floored);
    let kept = warp(&image(&star, |f| f), shift, Ringing::Kept);
    assert!(interior().any(|idx| unit[idx] > kept[idx] + 1e-3));
    for a in [0.01f32, 1.0, 100.0] {
        for b in [0.0f32, 1.0] {
            let warped = warp(&image(&star, |f| a * f + b), shift, Ringing::Floored);
            let tolerance = 2.0 * 2.0 * 36.0 * f32::EPSILON * 2.4 * (a + b);
            for idx in interior() {
                let expected = a * unit[idx] + b;
                assert!(
                    (warped[idx] - expected).abs() <= tolerance,
                    "a {a}, b {b}, pixel {idx}: {} against {expected}",
                    warped[idx]
                );
            }
        }
    }
}

/// A star of FWHM 2.5 px keeps its flux within 0.05%, over a sky of 0 and of a tenth of its peak,
/// on average over the sub-pixel phases.
#[test]
fn a_star_keeps_its_flux_over_any_sky() {
    let star = star(2.5);
    let flux: f64 = star.pixels().iter().map(|&f| f64::from(f)).sum();
    for sky in [0.0f32, 0.1] {
        let light = image(&star, |f| f + sky);
        let mean = phases()
            .map(|shift| {
                let warped = warp(&light, shift, Ringing::Floored);
                interior()
                    .map(|idx| f64::from(warped[idx] - sky))
                    .sum::<f64>()
            })
            .sum::<f64>()
            / 16.0;
        assert!(
            (mean / flux - 1.0).abs() < 5e-4,
            "sky {sky}: {mean} against {flux}"
        );
    }
}

/// A star clipped at a thirtieth of its peak has edges steep enough to undershoot the sky by over
/// 1% of the clipped level; floored, no pixel reads below the sky.
#[test]
fn a_clipped_star_never_reads_below_the_sky() {
    let (sky, clip) = (0.25f32, 1.0 / 30.0);
    let light = image(&star(2.5), |f| f.min(clip) + sky);
    let least = |ringing| {
        phases()
            .flat_map(|shift| {
                let warped = warp(&light, shift, ringing);
                interior().map(move |idx| warped[idx]).collect::<Vec<_>>()
            })
            .fold(f32::INFINITY, f32::min)
    };
    assert!(least(Ringing::Kept) < sky - 0.01 * clip);
    assert!(least(Ringing::Floored) >= sky);
}

/// A defect holding a fill of NaN, at each pixel within 3 of a star of FWHM 3 px: the samples it
/// touches are off by under 1% of the peak in the mean square, where dropping its tap was off by
/// 2.9%.
#[test]
fn a_defect_beside_a_star_moves_it_little() {
    let star = star(3.0);
    let whole = image(&star, |f| f);
    let shift = DVec2::new(0.375, 0.625);
    let expected = warp(&whole, shift, Ringing::Floored);
    let (mut squares, mut count) = (0.0, 0);
    for y in 13..=19 {
        for x in 13..=19 {
            let defect = SIZE.idx_of(USizeVec2::new(x, y));
            let mut light = whole.clone();
            light.set_flags(PixelFlags::from_fn(SIZE, |idx| {
                if idx == defect {
                    QualityFlags::DEFECT
                } else {
                    QualityFlags::default()
                }
            }));
            let config = WarpConfig::default();
            let warped = config.warp(&light, &WarpTransform::from(Transform::translation(shift)));
            for idx in interior() {
                if warped.coverage.pixels()[idx] < 1.0 {
                    let error = warped.image.channel(0).pixels()[idx] - expected[idx];
                    squares += f64::from(error * error);
                    count += 1;
                }
            }
        }
    }
    assert_eq!(count, 49 * 36);
    let rms = (squares / f64::from(count)).sqrt();
    assert!(rms < 0.01, "{rms}");
}
