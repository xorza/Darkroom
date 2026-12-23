//! L.A.Cosmic written plane by plane, each figure at every pixel of the frame and each pass from the
//! start: what the detector, which takes a figure where it is asked for, is held to.

use common::{Buffer2, Libm};
use glam::USizeVec2;

use crate::bg_mesh::color_mesh::ColorMesh;
use crate::calibration::cosmic_ray::BG_TILE_SIZE;
use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;
use crate::calibration::cosmic_ray::kept_out::KeptOut;
use crate::calibration::cosmic_ray::noise_model::{NoiseModel, PixelBg, PixelBgs};
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::masked_plane::MaskedPlane;
use crate::math::statistics;

/// What a pass leaves: the samples, and which of them it in-painted, in row-major order.
#[derive(Debug)]
pub(super) struct Cleaned {
    pub(super) data: Buffer2<f32>,
    pub(super) found: Vec<bool>,
}

/// The pixel `(dx, dy)` steps of `step` from `at`, the border pixel of its grid past the edge.
fn beside(data: &Buffer2<f32>, step: usize, at: USizeVec2, (dx, dy): (isize, isize)) -> USizeVec2 {
    let walk = |from: usize, steps: isize, limit: usize| {
        let mut at = from;
        for _ in 0..steps.abs() {
            if steps < 0 && at >= step {
                at -= step;
            } else if steps > 0 && at + step < limit {
                at += step;
            }
        }
        at
    };
    USizeVec2::new(walk(at.x, dx, data.width()), walk(at.y, dy, data.height()))
}

fn window_median(data: &Buffer2<f32>, step: usize, reach: isize) -> Buffer2<f32> {
    Buffer2::from_fn(data.size(), |at| {
        let mut window = Vec::new();
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let from = beside(data, step, at, (dx, dy));
                window.push(data[(from.x, from.y)]);
            }
        }
        statistics::median_mut(&mut window)
    })
}

/// `L⁺` as van Dokkum defines it: each pixel doubled on both axes, `[[0,−1,0],[−1,4,−1],[0,−1,0]]`
/// over that, clipped at 0, and its four quarters averaged.
fn laplacian(data: &Buffer2<f32>, step: usize) -> Buffer2<f32> {
    Buffer2::from_fn(data.size(), |at| {
        let value = |steps| {
            let from = beside(data, step, at, steps);
            f64::from(data[(from.x, from.y)])
        };
        let mut sum = 0.0;
        for (quarter_x, quarter_y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            // The quarter pixel's neighbour, in this pixel or in the next.
            let quarter = |dx: isize, dy: isize| {
                value((
                    (quarter_x + dx).div_euclid(2),
                    (quarter_y + dy).div_euclid(2),
                ))
            };
            let edge = 4.0 * quarter(0, 0)
                - quarter(-1, 0)
                - quarter(1, 0)
                - quarter(0, -1)
                - quarter(0, 1);
            sum += edge.max(0.0);
        }
        (sum / 4.0) as f32
    })
}

/// The pixels of the 3 × 3 box about any pixel of `source`, on its grid, that `keep` passes.
fn box_grown(
    data: &Buffer2<f32>,
    step: usize,
    source: &Buffer2<bool>,
    keep: impl Fn(USizeVec2) -> bool,
) -> Buffer2<bool> {
    Buffer2::from_fn(data.size(), |at| {
        let near = (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let from = beside(data, step, at, (dx, dy));
                source[(from.x, from.y)]
            })
        });
        near && keep(at)
    })
}

/// Every pixel `flagged` marks, from the median of the 5 × 5 around it that is not `unread`, a ring
/// wider at a time up to 15 × 15 where there is none, then from its sky.
pub(super) fn repaired(
    data: &Buffer2<f32>,
    step: usize,
    unread: impl Fn(USizeVec2) -> bool,
    flagged: impl Fn(USizeVec2) -> bool,
    sky: impl Fn(USizeVec2) -> f32,
) -> Buffer2<f32> {
    Buffer2::from_fn(data.size(), |at| {
        if !flagged(at) {
            return data[(at.x, at.y)];
        }
        for reach in 2..=7isize {
            let mut window = Vec::new();
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let from = beside(data, step, at, (dx, dy));
                    let of_ring = reach == 2 || dx.abs().max(dy.abs()) == reach;
                    if of_ring && !flagged(from) && !unread(from) {
                        window.push(data[(from.x, from.y)]);
                    }
                }
            }
            if !window.is_empty() {
                return statistics::median_mut(&mut window);
            }
        }
        sky(at)
    })
}

/// Whether each opposite pair of the eight mosaic pixels around `at` holds a tenth of its light.
fn is_star(
    data: &Buffer2<f32>,
    noise: NoiseModel,
    bg: impl Fn(USizeVec2) -> PixelBg,
    at: USizeVec2,
) -> bool {
    if at.x == 0 || at.y == 0 || at.x == data.width() - 1 || at.y == data.height() - 1 {
        return false;
    }
    let value = data[(at.x, at.y)];
    let own = bg(at);
    let light = value - own.local.sky - noise.noise(value, own);
    [(1, 0), (0, 1), (1, 1), (1, -1isize)]
        .into_iter()
        .all(|(dx, dy)| {
            let [before, after] = [(-dx, -dy), (dx, dy)].map(|(dx, dy): (isize, isize)| {
                let at = USizeVec2::new(
                    at.x.checked_add_signed(dx).unwrap(),
                    at.y.checked_add_signed(dy).unwrap(),
                );
                let local = bg(at).local;
                (data[(at.x, at.y)] - local.sky, local.noise)
            });
            let sigma = before.1.libm_hypot(after.1) / 2.0;
            f32::midpoint(before.0, after.0) + sigma >= 0.1 * light
        })
}

pub(super) fn clean(image: &CfaImage, config: &CosmicRayConfig) -> Cleaned {
    let cfa_type = image.cfa_type();
    let step = if cfa_type == CfaType::Mono { 1 } else { 2 };
    let mut data = image.data().clone();
    let size = data.size();
    let noise_model = NoiseModel::resolve(&config.noise, &image.metadata).unwrap();
    let kept_out = KeptOut::of(&data, image.flags());
    let mesh = ColorMesh::measure(
        MaskedPlane {
            pixels: &data,
            mask: kept_out.as_ref().map(|kept_out| &kept_out.never_flagged),
        },
        &cfa_type,
        BG_TILE_SIZE,
        image.metadata.derived.quantization_sigma().unwrap_or(0.0),
    );
    let bgs = PixelBgs {
        mesh: &mesh,
        flat_gain: None,
    };
    let bg = |at: USizeVec2| bgs.at(cfa_type.slot_at(at), at);
    let never = |at| {
        kept_out
            .as_ref()
            .is_some_and(|kept_out| kept_out.never_flagged.get_at(at))
    };
    let unread = |at| {
        kept_out
            .as_ref()
            .is_some_and(|kept_out| kept_out.unread.get_at(at))
    };

    let mut found = Buffer2::new_filled(size, false);
    for _ in 0..config.max_iterations {
        let median3 = window_median(&data, step, 1);
        let median7 = window_median(&median3, step, 3);
        let median5 = window_median(&data, step, 2);
        let laplacian = laplacian(&data, step);
        let noise = Buffer2::from_fn(size, |at| noise_model.noise(median5[(at.x, at.y)], bg(at)));
        let edge = Buffer2::from_fn(size, |at| {
            laplacian[(at.x, at.y)] / (2.0 * noise[(at.x, at.y)])
        });
        let smooth = window_median(&edge, step, 2);
        let significance = |at: USizeVec2| edge[(at.x, at.y)] - smooth[(at.x, at.y)];
        let free = |at: USizeVec2| !found[(at.x, at.y)] && !never(at);
        let hits = Buffer2::from_fn(size, |at| {
            let fine = (median3[(at.x, at.y)] - median7[(at.x, at.y)]).max(0.0);
            let contrast = (fine / noise[(at.x, at.y)]).max(0.01) * config.contrast_limit;
            free(at)
                && significance(at) > config.detection_sigma
                && significance(at) > contrast
                && !is_star(&data, noise_model, bg, at)
        });
        let inner = box_grown(&data, step, &hits, |at| {
            free(at) && significance(at) > config.detection_sigma
        });
        let outer = box_grown(&data, step, &inner, |at| {
            free(at) && significance(at) > config.detection_sigma * config.growth_fraction
        });
        if outer.iter().all(|&hit| !hit) {
            break;
        }
        for (found, &hit) in found.iter_mut().zip(outer.iter()) {
            *found |= hit;
        }
        data = repaired(
            &data,
            step,
            unread,
            |at| found[(at.x, at.y)],
            |at| bg(at).local.sky,
        );
    }
    Cleaned {
        data,
        found: found.into_vec(),
    }
}
