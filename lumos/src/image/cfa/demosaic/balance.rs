//! [`Balance`]: how a demosaic's kernels see the colors.

use crate::image::metadata::mosaic_noise::MosaicNoise;

/// What a kernel adds to the samples it reads and takes back out of those it writes: each color's
/// gain relative to green, so its direction decisions compare neighbours of one contrast, and a
/// level under all of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Balance {
    gains: [f32; 3],
    pedestal: f32,
}

/// How many σ above zero the darkest color's sky is raised to.
const SKY_SIGMAS: f32 = 3.0;

impl Balance {
    /// The samples as they are.
    pub(crate) const NONE: Self = Self::of_gains([1.0; 3]);

    /// `gains` alone.
    pub(crate) const fn of_gains(gains: [f32; 3]) -> Self {
        Self {
            gains,
            pedestal: 0.0,
        }
    }

    /// `gains`, and the level that keeps `noise`'s sky clear of zero, for a kernel that divides by
    /// its samples. A dark-subtracted sky below its own noise would have it divide by the noise.
    /// Nothing for a sky of [`SKY_SIGMAS`] and more: a level costs a star some of its contrast.
    pub(crate) fn raised(gains: [f32; 3], noise: &MosaicNoise) -> Self {
        let mut sigma = 0.0f32;
        let mut sky = f32::INFINITY;
        for ((gain, bg), level) in gains.into_iter().zip(noise.bg).zip(noise.sky) {
            sigma = sigma.max(gain * bg.sigma());
            sky = sky.min(gain * level);
        }
        Self {
            gains,
            pedestal: (SKY_SIGMAS * sigma - sky).max(0.0),
        }
    }

    /// `sample` of `color`, as a kernel reads it.
    #[inline(always)]
    pub(super) fn applied(&self, color: usize, sample: f32) -> f32 {
        sample * self.gains[color] + self.pedestal
    }

    /// `value` of `color`, as a kernel computed it, in the frame's own units.
    #[inline(always)]
    pub(super) fn removed(&self, color: usize, value: f32) -> f32 {
        (value - self.pedestal) / self.gains[color]
    }
}

#[cfg(test)]
mod tests {
    use crate::image::cfa::demosaic::balance::Balance;
    use crate::image::metadata::bg_split::BgSplit;
    use crate::image::metadata::mosaic_noise::MosaicNoise;

    /// Gains of 2, 1 and 4 over σ of 1, 3 and 0.5 give 2, 3 and 2, the largest 3; skies of 2, 5 and
    /// 1.5 give 4, 5 and 6, the smallest 4. So the level is 3·3 − 4 = 5, and none once the skies are
    /// 5 higher in each color's balanced units.
    #[test]
    fn a_sky_under_its_noise_is_raised_to_three_sigma() {
        let noise = |sky| MosaicNoise {
            bg: [1.0, 3.0, 0.5].map(BgSplit::of_sigma),
            sky,
            quantization_sigma: None,
            photosite_shares: [0.25, 0.5, 0.25],
        };
        let gains = [2.0, 1.0, 4.0];
        let raised = Balance::raised(gains, &noise([2.0, 5.0, 1.5]));
        assert_eq!(
            raised,
            Balance {
                gains,
                pedestal: 5.0
            }
        );
        assert_eq!(raised.applied(0, 1.5), 8.0);
        assert_eq!(raised.removed(0, 8.0), 1.5);
        assert_eq!(raised.applied(2, -0.25), 4.0);
        assert_eq!(raised.removed(2, 4.0), -0.25);
        assert_eq!(
            Balance::raised(gains, &noise([4.5, 10.0, 2.75])),
            Balance::of_gains(gains)
        );
    }
}
