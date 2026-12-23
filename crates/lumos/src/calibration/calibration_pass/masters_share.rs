//! The part of a calibrated light's noise its masters brought.

use crate::calibration::calibration_pass::CalibrationPass;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::per_color::PerColor;
use crate::noise::mosaic_sampling::MosaicSampling;
use crate::noise::{CLIP_SIGMAS, K_SIGMA_RESPONSE};

/// About how many pairs of a color the share is measured over: it scatters by the masters' spread
/// over the light's by `1/√n`, 0.8% of that ratio, and a report means it over the lights.
const SAMPLES_PER_COLOR: usize = 1 << 14;
/// The relative change of both clips that ends the passes: a clip a hundredth off moves the share by
/// far less than its scatter.
const CLIP_TOLERANCE: f64 = 1e-2;
/// A bound on the clip passes; the clips settle in a few.
const MAX_CLIP_PASSES: usize = 10;

/// The clip of one color's pairs, and the sums over the pairs it kept, of the light's differences
/// `c` and of the masters' `m`.
#[derive(Debug, Clone, Copy)]
struct ColorPairs {
    light_reach: f64,
    masters_reach: f64,
    settled: bool,
    count: f64,
    cc: f64,
    mm: f64,
    cm: f64,
}

impl ColorPairs {
    const UNCLIPPED: Self = Self {
        light_reach: f64::INFINITY,
        masters_reach: f64::INFINITY,
        settled: false,
        count: 0.0,
        cc: 0.0,
        mm: 0.0,
        cm: 0.0,
    };

    /// The clip these sums give the next pass, its own sums empty.
    fn next(self) -> Self {
        Self {
            light_reach: CLIP_SIGMAS * (self.cc / self.count).sqrt(),
            masters_reach: CLIP_SIGMAS * (self.mm / self.count).sqrt(),
            ..Self::UNCLIPPED
        }
    }

    fn close_to(self, next: Self) -> bool {
        (self.light_reach - next.light_reach).abs() <= CLIP_TOLERANCE * next.light_reach
            && (self.masters_reach - next.masters_reach).abs()
                <= CLIP_TOLERANCE * next.masters_reach
    }

    fn add(&mut self, light: f64, masters: f64) {
        if light.abs() <= self.light_reach && masters.abs() <= self.masters_reach {
            self.count += 1.0;
            self.cc += light * light;
            self.mm += masters * masters;
            self.cm += light * masters;
        }
    }

    fn share(self) -> f32 {
        if self.cc > 0.0 {
            let kept = K_SIGMA_RESPONSE * K_SIGMA_RESPONSE;
            (-self.cm / (self.cc * kept)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }
}

impl CalibrationPass<'_> {
    /// The share of `light`'s background noise variance, of each color, that this pass's masters
    /// brought: noise every light calibrated by them holds alike. `None` for a pass that took
    /// nothing from the light. `light` is what [`Self::apply`] left, its defects flagged.
    ///
    /// Calibration takes the masters' noise from the light, so between two photosites the light's
    /// difference goes against the masters' by the variance of that noise, and by it alone: the
    /// sensor's fixed pattern, which the masters hold too and which a spread of theirs would count,
    /// is in the light before calibration and gone after it. The masters' difference is
    /// `(ΔS + c·ΔF)/F` for the sum subtracted `S`, the flat `F` and the light's level `c`, the first
    /// order of `(L − S)/F`. Pairs are of same-color neighbours, a flagged photosite in none, both
    /// differences clipped at 3σ: that keeps `v` of the light's variance, the square of
    /// [`K_SIGMA_RESPONSE`], and `v²` of a weak covariance, so the ratio is taken over `v`.
    pub(crate) fn masters_share(&self, light: &CfaImage) -> Option<PerColor<f32>> {
        if self.subtracted.is_empty() && self.flat.is_none() {
            return None;
        }
        let samples = light.data();
        let cfa = light.cfa_type();
        let flags = light.flags();
        let sampling = MosaicSampling {
            size: samples.size(),
            cfa,
            excluded: |idx: usize| flags.is_some_and(|flags| flags.is_flagged(idx)),
            per_color: SAMPLES_PER_COLOR,
        };
        let subtracted =
            |idx: usize| -> f64 { self.subtracted.iter().map(|term| term.at(idx)).sum() };
        let divisor = |idx: usize| self.flat.map_or(1.0, |flat| f64::from(flat[idx]));

        let mut colors = [ColorPairs::UNCLIPPED; 3];
        for _ in 0..MAX_CLIP_PASSES {
            let mut next = colors;
            for (next, color) in next.iter_mut().zip(&colors) {
                if !color.settled && color.count > 0.0 {
                    *next = color.next();
                }
            }
            sampling.for_each_pair(|pair| {
                let color = &mut next[pair.color];
                if color.settled {
                    return;
                }
                let [a, b] = pair.idxs(samples.width());
                let (light_a, light_b) = (f64::from(samples[a]), f64::from(samples[b]));
                let (flat_a, flat_b) = (divisor(a), divisor(b));
                let level = f64::midpoint(light_a, light_b);
                let masters = subtracted(a) - subtracted(b) + level * (flat_a - flat_b);
                color.add(light_a - light_b, masters / f64::midpoint(flat_a, flat_b));
            });
            for (next, color) in next.iter_mut().zip(&colors) {
                next.settled |= next.count == 0.0 || color.close_to(*next);
            }
            colors = next;
            if colors.iter().all(|color| color.settled) {
                break;
            }
        }
        Some(PerColor::from_fn(&cfa, |slot| colors[slot].share()))
    }
}
