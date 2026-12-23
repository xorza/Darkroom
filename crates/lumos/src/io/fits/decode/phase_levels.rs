//! [`PhaseLevels`]: whether the pixels of a sensor frame that names no pattern show a mosaic.

use common::Buffer2;

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::math::statistics::median_mad::MedianMad;

/// The most samples a position's median is taken from: its error is then 1.25σ/256, a hundredth of
/// the difference it is held to.
const SAMPLES_MAX: usize = 1 << 16;

/// The fewest samples a position's median is judged from, whose error, 0.04σ, leaves the difference
/// of two medians nine times below the half of σ they are held to.
const SAMPLES_MIN: usize = 1 << 10;

/// The medians of the four positions of a 2 × 2 grid, row by row, and the mean of their
/// `1.4826·MAD`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PhaseLevels {
    pub(super) medians: [f32; 4],
    pub(super) sigma: f32,
}

impl PhaseLevels {
    /// The levels of `plane` over an even grid of its pixels that hold a measurement, `None` where
    /// a position has too few to judge.
    pub(super) fn measure(plane: &Buffer2<f32>, flags: Option<&PixelFlags>) -> Option<Self> {
        let width = plane.width();
        let cells = (width / 2) * (plane.height() / 2);
        let share = cells.div_ceil(SAMPLES_MAX).max(1);
        let step = share.isqrt() + usize::from(share.isqrt().pow(2) < share);
        let measured =
            |idx: usize| flags.is_none_or(|flags| !flags.at(idx).intersects(QualityFlags::NO_DATA));
        let pixels = plane.pixels();
        let mut samples = Vec::new();
        let mut medians = [0.0; 4];
        let mut sigma = 0.0;
        for (position, median) in medians.iter_mut().enumerate() {
            samples.clear();
            for y in (0..plane.height() / 2).step_by(step) {
                let row = (2 * y + position / 2) * width;
                samples.extend(
                    (0..width / 2)
                        .step_by(step)
                        .map(|x| row + 2 * x + position % 2)
                        .filter(|&idx| measured(idx))
                        .map(|idx| pixels[idx]),
                );
            }
            if samples.len() < SAMPLES_MIN {
                return None;
            }
            let stats = MedianMad::of_mut(&mut samples);
            *median = stats.median;
            sigma += stats.sigma() / 4.0;
        }
        Some(Self { medians, sigma })
    }

    /// Whether the four positions read levels a mono sensor does not: further apart than half of σ,
    /// which their medians' errors stay far below, and than 1 % of their mean, which spares a flat,
    /// whose noise is small against the slight unevenness of a sensor's rows and columns. Two
    /// opposite positions must read alike as well, as the two greens of a Bayer pattern do: a
    /// sensor that reads its odd rows or columns through a circuit of their own sets both pairs
    /// apart.
    ///
    /// Not caught: a sky too dark to tell the colors apart, and X-Trans, whose period of three
    /// spreads each color evenly over the four positions.
    pub(super) fn shows_mosaic(&self) -> bool {
        let [top_left, top_right, bottom_left, bottom_right] = self.medians;
        let largest = self.medians.iter().copied().fold(f32::MIN, f32::max);
        let least = self.medians.iter().copied().fold(f32::MAX, f32::min);
        let mean = self.medians.iter().sum::<f32>() / 4.0;
        let spread = largest - least;
        let opposite = (top_left - bottom_right)
            .abs()
            .min((top_right - bottom_left).abs());
        spread > 0.5 * self.sigma && spread > 0.01 * mean.abs() && opposite <= 0.5 * spread
    }
}

#[cfg(test)]
mod tests {
    use common::Buffer2;

    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::io::fits::decode::phase_levels::PhaseLevels;

    /// 64 × 64 pixels hold 1024 at each position, whose levels 10, 20, 30 and 40 swing by ±1 from
    /// cell to cell with a third at the level itself: each median is the level and each MAD 1, so σ
    /// is the σ of one MAD. A row fewer leaves 992, too few to judge, and so do pixels without a
    /// measurement, which a larger plane leaves out: a corner of 1000 in place of 10 does not move
    /// its median.
    #[test]
    fn the_levels_are_the_medians_of_the_measured_pixels() {
        let level = |x: usize, y: usize| {
            let swing = ((x / 2 + y / 2) % 3) as f32 - 1.0;
            10.0 * (1 + x % 2 + 2 * (y % 2)) as f32 + swing
        };
        let plane = |width, height| Buffer2::from_fn((width, height), |at| level(at.x, at.y));
        let levels = PhaseLevels::measure(&plane(64, 64), None).unwrap();
        assert_eq!(levels.medians, [10.0, 20.0, 30.0, 40.0]);
        assert!((levels.sigma - 1.4826).abs() < 0.01, "{levels:?}");
        assert_eq!(PhaseLevels::measure(&plane(64, 63), None), None);
        assert_eq!(PhaseLevels::measure(&plane(63, 64), None), None);
        assert_eq!(PhaseLevels::measure(&plane(1, 1), None), None);

        let mut holed = plane(128, 64);
        let corner: Vec<usize> = (0..64 * 128)
            .filter(|idx| idx % 128 < 64 && idx % 2 == 0 && (idx / 128) % 2 == 0)
            .collect();
        for &idx in &corner {
            holed.pixels_mut()[idx] = 1000.0;
        }
        let flags = PixelFlags::at_idxs(holed.size(), QualityFlags::NO_DATA, &corner);
        let levels = PhaseLevels::measure(&holed, flags.as_ref()).unwrap();
        assert_eq!(levels.medians, [10.0, 20.0, 30.0, 40.0]);
    }

    /// Four levels are a mosaic past half of σ and past 1 % of their mean, with two opposite
    /// positions alike. A sky of 25, 50, 50 and 25 over 1000 at σ 7 is 25 apart, past 3.5 and
    /// 10.4. A mono flat at 30 000 whose odd columns read 0.5 % more is 150 apart, short of 300.
    /// Odd columns 2 % higher part both pairs.
    #[test]
    fn a_mosaic_is_told_from_noise_a_flat_and_a_readout_pattern() {
        for (medians, sigma, mosaic) in [
            ([1025.0, 1050.0, 1050.0, 1025.0], 7.0, true),
            ([1050.0, 1025.0, 1025.0, 1080.0], 7.0, true),
            ([1025.0, 1050.0, 1050.0, 1025.0], 49.0, true),
            ([1025.0, 1050.0, 1050.0, 1025.0], 50.0, false),
            ([3000.0, 3025.0, 3025.0, 3000.0], 7.0, false),
            ([1000.0, 1000.2, 1000.1, 1000.0], 7.0, false),
            ([30_000.0, 30_150.0, 30_000.0, 30_150.0], 90.0, false),
            ([30_000.0, 30_600.0, 30_000.0, 30_600.0], 90.0, false),
            ([30_000.0, 30_000.0, 30_600.0, 30_600.0], 90.0, false),
            ([20_000.0, 30_000.0, 30_000.0, 18_000.0], 90.0, true),
            ([0.0; 4], 0.0, false),
        ] {
            assert_eq!(
                PhaseLevels { medians, sigma }.shows_mosaic(),
                mosaic,
                "{medians:?} at {sigma}"
            );
        }
    }
}
