//! [`StarBalance`]: the gains that balance a mosaic's colors, from the light in it.

use common::{PerWorker, USize2, par};
use glam::USizeVec2;
use rayon::prelude::*;

use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::mosaic::Mosaic;
use crate::math::statistics;

/// The gains, relative to green, that give a mosaic's stars equal contrast in its colors, which is
/// what a demosaic that interpolates color differences assumes of them.
///
/// Read off the pattern's cells that hold light: a cell's mean in each color less the sky's there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StarBalance {
    gains: [f32; 3],
    /// The cells read.
    cells: usize,
}

/// The side of the tile a cell's sky and noise are measured in, in pixels at the most: a gradient or
/// a nebula is level across it.
const TILE_PX: usize = 128;

/// How far above the sky the two colors that show a cell's light the least must stand together, in
/// σ. Two of them, as a hot photosite or a hit shows in one alone; and a sum, so no color's own
/// noise picks its cells.
const MIN_SIGNIFICANCE: f64 = 7.0;

/// The fewest cells a balance is read off.
const MIN_CELLS: usize = 64;

/// The most one color may be raised or lowered.
const MAX_GAIN: f64 = 8.0;

/// The light a tile's cells hold above its sky, by color.
#[derive(Debug, Clone, Copy, Default)]
struct Excess {
    light: [f64; 3],
    cells: usize,
}

/// What a mosaic states of its samples that bounds what a cell of them can show.
#[derive(Debug, Clone, Copy)]
struct SampleLimits {
    /// The level a photosite is clipped at where no flag says so.
    saturation: Option<f32>,
    /// The σ of one photosite's rounding.
    quantization_sigma: Option<f32>,
}

/// One tile's cells, by color.
#[derive(Debug, Default)]
struct TileCells {
    means: [Vec<f32>; 3],
    work: Vec<f32>,
}

impl StarBalance {
    /// The balance of `mosaic`'s stars; `None` on a mono sensor, and where fewer than
    /// [`MIN_CELLS`] cells hold light in two colors at the least. A clipped photosite counts none,
    /// flagged or not: in samples whose decoder flagged no saturation it is told by its level.
    pub(crate) fn measure(mosaic: &CfaImage) -> Option<Self> {
        let pattern = mosaic.cfa_type().mosaic()?;
        let period = pattern.period();
        let USize2 { width, height } = mosaic.size();
        let across = TILE_PX / period;
        // The tiles share a remainder, so each is a whole one at the least.
        let cols = Self::spans(width / period, across);
        let tiles: Vec<[USizeVec2; 2]> = Self::spans(height / period, across)
            .into_iter()
            .flat_map(|[top, bottom]| {
                cols.iter().map(move |&[left, right]| {
                    [USizeVec2::new(left, top), USizeVec2::new(right, bottom)]
                })
            })
            .collect();
        let facts = &mosaic.metadata.derived;
        let limits = SampleLimits {
            saturation: facts.unflagged_saturation(),
            quantization_sigma: facts.quantization_sigma(),
        };
        let scratch = PerWorker::new(TileCells::default);
        let found: Vec<Excess> = par::iter(&tiles)
            .map(|&tile| scratch.get().measure(mosaic, limits, pattern, tile))
            .collect();
        let Excess { light, cells } = found.iter().fold(Excess::default(), |total, tile| Excess {
            light: [0, 1, 2].map(|color| total.light[color] + tile.light[color]),
            cells: total.cells + tile.cells,
        });
        (cells >= MIN_CELLS && light.iter().all(|&light| light > 0.0)).then(|| Self {
            gains: light.map(|own| (light[1] / own).clamp(1.0 / MAX_GAIN, MAX_GAIN) as f32),
            cells,
        })
    }

    pub(crate) const fn gains(&self) -> [f32; 3] {
        self.gains
    }

    pub(crate) const fn cells(&self) -> usize {
        self.cells
    }

    /// `count` cells in runs of `across` or more, each as its first and the one past its last; one
    /// run where they are fewer.
    fn spans(count: usize, across: usize) -> Vec<[usize; 2]> {
        let runs = (count / across).max(1);
        (0..runs)
            .map(|run| [run, run + 1].map(|edge| edge * count / runs))
            .collect()
    }
}

impl TileCells {
    /// The light of `mosaic` above its sky in the cells from `start` to `end`, those with a flagged
    /// or a clipped photosite left out.
    ///
    /// A color's noise is at least its rounding's, over the photosites a cell averages: under a sky
    /// quieter than a step most cells hold one value, and their MAD reads 0.
    fn measure(
        &mut self,
        mosaic: &CfaImage,
        limits: SampleLimits,
        pattern: Mosaic,
        [start, end]: [USizeVec2; 2],
    ) -> Excess {
        let Self { means, work } = self;
        for means in &mut *means {
            means.clear();
        }
        let period = pattern.period();
        let width = mosaic.size().width;
        let samples = mosaic.data().pixels();
        let flags = mosaic.flags();
        let mut photosites = [0u8; 3];
        for cell_y in start.y..end.y {
            for cell_x in start.x..end.x {
                let mut sums = [0.0f32; 3];
                let mut counts = [0u8; 3];
                let mut unusable = false;
                for y in cell_y * period..(cell_y + 1) * period {
                    for x in cell_x * period..(cell_x + 1) * period {
                        let idx = y * width + x;
                        let color = pattern.slot_at(USizeVec2::new(x, y));
                        sums[color] += samples[idx];
                        counts[color] += 1;
                        unusable |= flags.is_some_and(|flags| flags.is_flagged(idx))
                            || limits.saturation.is_some_and(|level| samples[idx] >= level);
                    }
                }
                photosites = counts;
                if !unusable {
                    for ((means, sum), count) in means.iter_mut().zip(sums).zip(counts) {
                        means.push(sum / f32::from(count));
                    }
                }
            }
        }
        let count = means[0].len();
        if count == 0 {
            return Excess::default();
        }
        let rounding = limits.quantization_sigma.unwrap_or(0.0);
        let sky = [0, 1, 2].map(|color| {
            let means = &mut means[color];
            work.clone_from(means);
            let median = statistics::median_mut(work);
            let mad = statistics::mad_with_scratch(means, median, work);
            let rounding = rounding / f32::from(photosites[color]).sqrt();
            (median, statistics::sigma_of_mad(mad, count).max(rounding))
        });
        // A color that neither scatters nor states its rounding shows no noise to tell light from.
        if sky.iter().any(|&(_, sigma)| sigma <= 0.0) {
            return Excess::default();
        }
        let mut found = Excess::default();
        let [red, green, blue] = &*means;
        for ((&red, &green), &blue) in red.iter().zip(green).zip(blue) {
            let cell = [red, green, blue];
            let light = [0, 1, 2].map(|color| f64::from(cell[color] - sky[color].0));
            let shown = [0, 1, 2].map(|color| light[color] / f64::from(sky[color].1));
            let strongest = shown.into_iter().fold(f64::NEG_INFINITY, f64::max);
            let others = (shown.iter().sum::<f64>() - strongest) / std::f64::consts::SQRT_2;
            if others > MIN_SIGNIFICANCE {
                found.cells += 1;
                for (total, light) in found.light.iter_mut().zip(light) {
                    *total += light;
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use common::USize2;
    use glam::{DVec2, USizeVec2};

    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::cfa_image::CfaImage;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::image::cfa::star_balance::StarBalance;
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::{QualityFlags, SATURATION_FRACTION};
    use crate::internals::cfa::{XTRANS_PATTERN, make_cfa};
    use crate::math::pixel_gaussian::PixelGaussian;
    use crate::noise::QUANTIZATION_SIGMA_PER_STEP;
    use common::Rng;

    const PATTERNS: [CfaType; 2] = [
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Grbg)),
        CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
    ];
    const NOISE: f32 = 1e-3;
    const SKY: f64 = 0.05;
    /// Between the stars, whose light all lies within half of it.
    const PITCH: usize = 24;

    /// A square of `per_side` by `per_side` white stars of FWHM 2 px, one to a [`PITCH`], each at a
    /// random phase of either pattern and of a random peak.
    #[derive(Debug)]
    struct Field {
        size: USize2,
        stars: Vec<(DVec2, f64)>,
        light: Vec<f64>,
    }

    impl Field {
        fn new(per_side: usize, rng: &mut Rng) -> Self {
            Self::of_peaks(per_side, 0.02..0.5, rng)
        }

        fn of_peaks(per_side: usize, peaks: Range<f64>, rng: &mut Rng) -> Self {
            let size = USize2::new(per_side * PITCH, per_side * PITCH);
            let gaussian = PixelGaussian {
                sigma: 2.0 / 2.354_82,
            };
            let mut light = vec![0.0; size.pixel_count()];
            let mut stars = Vec::new();
            for corner in (0..per_side * per_side)
                .map(|idx| USizeVec2::new(idx % per_side, idx / per_side) * PITCH)
            {
                let mut place = || 8.5 + 6.0 * f64::from(rng.unit_f32());
                let centre = DVec2::new(place(), place());
                let peak = peaks.start + (peaks.end - peaks.start) * f64::from(rng.unit_f32());
                stars.push((corner.as_dvec2() + centre, peak));
                for y in 0..PITCH {
                    for x in 0..PITCH {
                        light[(corner.y + y) * size.width + corner.x + x] = peak
                            * gaussian.mean_at(x as f64 - centre.x)
                            * gaussian.mean_at(y as f64 - centre.y);
                    }
                }
            }
            Self { size, stars, light }
        }

        /// The field through `cfa_type`, whose colors respond by `response`.
        fn seen(&self, cfa_type: CfaType, response: [f64; 3], rng: &mut Rng) -> CfaImage {
            let samples = self
                .light
                .iter()
                .enumerate()
                .map(|(idx, light)| {
                    let pos = USizeVec2::new(idx % self.size.width, idx / self.size.width);
                    let response = response[cfa_type.slot_at(pos)];
                    ((SKY + light) * response) as f32 + NOISE * rng.standard_normal() as f32
                })
                .collect();
            make_cfa(self.size, samples, cfa_type)
        }

        /// How far the stars' mean flux in `channel` of `mosaic`'s demosaic is off, over 6 px around
        /// each.
        fn flux_error(&self, mosaic: CfaImage, channel: usize, response: f64) -> f64 {
            let image = mosaic.demosaic_measured(MarkesteijnPasses::One);
            let plane = image.channel(channel);
            let errors = self.stars.iter().map(|&(centre, _)| {
                let (mut found, mut held) = (0.0, 0.0);
                let first = (centre - 6.0).ceil().as_usizevec2();
                for y in first.y..first.y + 12 {
                    for x in first.x..first.x + 12 {
                        if USizeVec2::new(x, y).as_dvec2().distance(centre) <= 6.0 {
                            found += f64::from(plane[(x, y)]) / response - SKY;
                            held += self.light[y * self.size.width + x];
                        }
                    }
                }
                found / held - 1.0
            });
            errors.sum::<f64>() / self.stars.len() as f64
        }
    }

    /// The gains are the inverse of the response, whatever the pattern: off 900 stars within 1.4 % on
    /// Bayer and 3.6 % on X-Trans over 12 seeds, low, as a star's edge passes where it happens to
    /// fall on red. Red photosites worth a quarter as much, their noise too, take four times the
    /// gain, exactly, as a quarter is a power of two.
    #[test]
    fn the_gains_undo_the_response() {
        for (cfa_type, off_max) in PATTERNS.into_iter().zip([0.02, 0.05]) {
            let mut rng = Rng::seeded(11);
            let field = Field::new(30, &mut rng);
            let mosaic = field.seen(cfa_type, [0.5, 1.0, 0.7], &mut rng);
            let [red, green, blue] = StarBalance::measure(&mosaic).unwrap().gains();
            assert!((red / 2.0 - 1.0).abs() < off_max, "{cfa_type:?}: {red}");
            assert_eq!(green, 1.0);
            assert!((blue * 0.7 - 1.0).abs() < off_max, "{cfa_type:?}: {blue}");

            let mut dimmed = mosaic;
            let width = field.size.width;
            for (idx, sample) in dimmed.data_mut().pixels_mut().iter_mut().enumerate() {
                if cfa_type.slot_at(USizeVec2::new(idx % width, idx / width)) == 0 {
                    *sample *= 0.25;
                }
            }
            let gains = StarBalance::measure(&dimmed).unwrap().gains();
            assert_eq!(gains, [4.0 * red, 1.0, blue]);
        }
    }

    /// Stars of FWHM 2 px through a response of 0.5, 1 and 0.5 keep their red and blue flux within
    /// 2 %, with nothing stated of the balance; read at gains of 1 they came out 23 to 26 % too
    /// bright.
    #[test]
    fn a_star_keeps_its_red_and_blue_light() {
        for cfa_type in PATTERNS {
            let mut rng = Rng::seeded(12);
            let field = Field::new(16, &mut rng);
            let mosaic = field.seen(cfa_type, [0.5, 1.0, 0.5], &mut rng);
            for channel in [0, 2] {
                let error = field.flux_error(mosaic.clone(), channel, 0.5);
                assert!(error.abs() < 0.02, "{cfa_type:?} {channel}: {error}");
            }
        }
    }

    /// Light in one color alone shows no balance: a field of hot photosites has none, and one
    /// photosite in a thousand hot among the stars moves theirs by under 5 %. Nor does a sky with
    /// no star, a sky with no noise, a flagged star, or a mono sensor.
    #[test]
    fn hot_photosites_and_an_empty_sky_show_no_balance() {
        let cfa_type = PATTERNS[0];
        let mut rng = Rng::seeded(13);
        let field = Field::new(30, &mut rng);
        let empty = Field {
            light: vec![0.0; field.light.len()],
            stars: Vec::new(),
            ..field
        };
        let with_hits = |mut mosaic: CfaImage, rng: &mut Rng| {
            for _ in 0..field.light.len() / 1000 {
                let idx = rng.next_u64() as usize % field.light.len();
                mosaic.data_mut()[idx] += 0.3;
            }
            mosaic
        };
        let sky = empty.seen(cfa_type, [0.5, 1.0, 0.5], &mut rng);
        assert_eq!(StarBalance::measure(&sky), None);
        assert_eq!(StarBalance::measure(&with_hits(sky, &mut rng)), None);

        let stars = field.seen(cfa_type, [0.5, 1.0, 0.5], &mut rng);
        let [red, _, blue] = StarBalance::measure(&with_hits(stars.clone(), &mut rng))
            .unwrap()
            .gains();
        for gain in [red, blue] {
            assert!((gain / 2.0 - 1.0).abs() < 0.05, "{gain}");
        }

        let mut flagged = stars.clone();
        flagged.set_flags(PixelFlags::from_fn(field.size, |idx| {
            if field.light[idx] > f64::from(NOISE) {
                QualityFlags::SATURATED
            } else {
                QualityFlags::default()
            }
        }));
        assert_eq!(StarBalance::measure(&flagged), None);

        let flat = make_cfa(field.size, vec![0.1; field.light.len()], cfa_type);
        assert_eq!(StarBalance::measure(&flat), None);
        let mono = make_cfa(field.size, stars.data().pixels().to_vec(), CfaType::Mono);
        assert_eq!(StarBalance::measure(&mono), None);
    }

    /// A clipped photosite counts none whether a flag names it or its level alone: stars of up to
    /// four times the ceiling, clipped there, read the same balance of a mosaic that flags no
    /// saturation as of one that flags every sample at 0.95 or above.
    #[test]
    fn a_clipped_star_is_left_out_with_and_without_its_flags() {
        let cfa_type = PATTERNS[0];
        let mut rng = Rng::seeded(15);
        let field = Field::of_peaks(30, 0.02..4.0, &mut rng);
        let mut unflagged = field.seen(cfa_type, [0.5, 1.0, 0.5], &mut rng);
        for sample in unflagged.data_mut().pixels_mut() {
            *sample = sample.min(1.0);
        }
        let mut flagged = unflagged.clone();
        let samples = unflagged.data().pixels();
        flagged.set_flags(PixelFlags::from_fn(field.size, |idx| {
            if samples[idx] >= SATURATION_FRACTION {
                QualityFlags::SATURATED
            } else {
                QualityFlags::default()
            }
        }));
        flagged.metadata.derived.mark_saturation_flagged();
        let balance = StarBalance::measure(&unflagged);
        assert!(balance.is_some());
        assert_eq!(StarBalance::measure(&flagged), balance);
    }

    /// A sky quieter than a step still shows its stars. Noise of 0.6 of a step on a sky of whole
    /// steps rounds to it in 59.5 % of the photosites, so a color of one photosite a cell has a MAD
    /// of 0; the rounding the frame states is the noise its stars, of 200 steps and more, stand
    /// above. The sky alone still shows none.
    #[test]
    fn a_sky_quieter_than_a_step_shows_its_stars() {
        const STEP: f64 = 1.0 / 16_384.0;
        let cfa_type = PATTERNS[0];
        let response = [0.5, 1.0, 0.5];
        let mut rng = Rng::seeded(16);
        let field = Field::of_peaks(30, 400.0..5000.0, &mut rng);
        let mut seen = |stars: f64| {
            let samples = field
                .light
                .iter()
                .enumerate()
                .map(|(idx, light)| {
                    let pos = USizeVec2::new(idx % field.size.width, idx / field.size.width);
                    let steps = (100.0 + stars * light) * response[cfa_type.slot_at(pos)];
                    ((steps + 0.6 * rng.standard_normal()).round() * STEP) as f32
                })
                .collect();
            let mut mosaic = make_cfa(field.size, samples, cfa_type);
            mosaic
                .metadata
                .derived
                .set_quantization_sigma(Some(QUANTIZATION_SIGMA_PER_STEP * STEP as f32));
            mosaic
        };
        let [red, green, blue] = StarBalance::measure(&seen(1.0)).unwrap().gains();
        assert_eq!(green, 1.0);
        for gain in [red, blue] {
            assert!((gain / 2.0 - 1.0).abs() < 0.05, "{gain}");
        }
        assert_eq!(StarBalance::measure(&seen(0.0)), None);
    }

    /// One star is too few cells, so the file's balance is taken: the demosaic is the same bits
    /// as without it only where the stars give one.
    #[test]
    fn the_stated_balance_is_second_to_the_stars() {
        let cfa_type = PATTERNS[0];
        for (per_side, stated_matters) in [(10, false), (1, true)] {
            let mut rng = Rng::seeded(14);
            let field = Field::new(per_side, &mut rng);
            let unstated = field.seen(cfa_type, [0.5, 1.0, 0.5], &mut rng);
            let mut stated = unstated.clone();
            stated.metadata.header.camera_white_balance = Some([3.0, 1.0, 3.0, 1.0]);
            let [unstated, stated] =
                [unstated, stated].map(|mosaic| mosaic.demosaic_measured(MarkesteijnPasses::One));
            assert_eq!(
                unstated.channel(0).pixels() != stated.channel(0).pixels(),
                stated_matters,
                "{per_side}"
            );
        }
    }
}
