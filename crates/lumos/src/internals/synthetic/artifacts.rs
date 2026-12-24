//! Artifact generators for synthetic test images: cosmic rays and CFA (Bayer) pattern artifacts.

use std::ops::Range;

use common::Buffer2;

use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_color::CfaColor;
use common::Rng;
use glam::USizeVec2;

/// `count` random cosmic-ray hits, each of an amplitude drawn uniformly from `amplitude`, placed
/// by the generator `seed` starts.
#[derive(Debug, Clone)]
pub(crate) struct CosmicRays {
    pub(crate) count: usize,
    pub(crate) amplitude: Range<f32>,
    pub(crate) seed: u64,
}

impl CosmicRays {
    /// Add the hits to `pixels`, returning where each landed.
    #[expect(
        clippy::cast_sign_loss,
        reason = "synthetic fixtures are small images with non-negative coordinates"
    )]
    pub(crate) fn add_to(self, pixels: &mut Buffer2<f32>) -> Vec<USizeVec2> {
        let Self {
            count,
            amplitude,
            seed,
        } = self;
        let (width, height) = (pixels.width(), pixels.height());
        let mut poss = Vec::with_capacity(count);

        let mut rng = Rng::seeded(seed);

        for _ in 0..count {
            let x = (rng.unit_f32() * width as f32) as usize;
            let y = (rng.unit_f32() * height as f32) as usize;
            let amp = amplitude.start + rng.unit_f32() * (amplitude.end - amplitude.start);

            pixels[y * width + x] += amp;

            if rng.unit_f32() > 0.7 {
                let bleed = amp * 0.15;
                if x > 0 {
                    pixels[y * width + x - 1] += bleed;
                }
                if x < width - 1 {
                    pixels[y * width + x + 1] += bleed;
                }
            }

            poss.push(USizeVec2::new(x, y));
        }

        poss
    }
}

/// Scale red by `1 + 0.5·strength` and blue by `1 - 0.3·strength`, the checkerboard a debayered
/// image shows when its channels differ in sensitivity.
pub(crate) fn add_bayer_pattern(pixels: &mut Buffer2<f32>, strength: f32, pattern: BayerPattern) {
    let (width, height) = (pixels.width(), pixels.height());
    let r_factor = 1.0 + strength * 0.5;
    let b_factor = 1.0 - strength * 0.3;

    for y in 0..height {
        for x in 0..width {
            let factor = match pattern.color_at(USizeVec2::new(x, y)) {
                CfaColor::Red => r_factor,
                CfaColor::Blue => b_factor,
                CfaColor::Green => 1.0,
            };

            let idx = y * width + x;
            pixels[idx] *= factor;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::internals::synthetic::artifacts::*;

    /// Each of the ten positions returned holds a hit of at least 0.5, and every other lit pixel is
    /// what one bled into, on its left or its right.
    #[test]
    fn cosmic_rays_land_where_they_say() {
        let mut pixels = Buffer2::<f32>::new_default((64, 64));

        let poss = CosmicRays {
            count: 10,
            amplitude: 0.5..1.0,
            seed: 12345,
        }
        .add_to(&mut pixels);

        assert_eq!(poss.len(), 10);

        let hits: Vec<usize> = poss.iter().map(|pos| pos.y * 64 + pos.x).collect();
        for &hit in &hits {
            assert!(pixels[hit] >= 0.5, "{hit}: {}", pixels[hit]);
        }
        for (idx, _) in pixels.iter().enumerate().filter(|&(_, &p)| p > 0.0) {
            let beside = hits
                .iter()
                .any(|&hit| hit / 64 == idx / 64 && hit.abs_diff(idx) <= 1);
            assert!(beside, "{idx} is lit by no hit");
        }
    }
}
