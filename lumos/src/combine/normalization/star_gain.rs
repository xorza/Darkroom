//! [`StarGain`]: the gain between two frames, from the stars their registration matched.

use arrayvec::ArrayVec;
use common::Libm;

use crate::math::statistics::MEDIAN_ERROR;
use crate::math::statistics::median_mad::MedianMad;
use crate::registration::registration_result::RegistrationResult;
use crate::star_detection::centroid::star_photometry::{StarFlux, StarPhotometry};

/// The fewest pairs that give a gain: their median's error is 0.4 of one pair's.
const MIN_PAIRS: usize = 10;

/// A pair counts from this SNR on both sides: a 5% error of a flux, below which the logarithm of a
/// ratio is no longer symmetric about its value.
const MIN_SNR: f64 = 20.0;

/// The gain that carries one channel of a frame onto the reference, and its relative standard error.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StarGain {
    pub(crate) gain: f32,
    pub(crate) relative_error: f64,
}

/// One star's `ln(F_ref/F_frame)`, and that logarithm's variance by the two fluxes' own noise.
#[derive(Debug, Clone, Copy)]
struct LogRatio {
    value: f64,
    variance: f64,
}

impl StarGain {
    /// One a channel, from the stars `registration` matched between `reference` and `frame`;
    /// `None` when no channel has [`MIN_PAIRS`]. A channel with fewer takes the gain of the
    /// channel that measured its own best: the exposure and the haze are the frame's, and the air
    /// tells its colors apart by far less than a guess of 1 or a few bright pixels miss it by. So a
    /// frame's channels never mix this gain with another's.
    ///
    /// A warp keeps a star's surface brightness, not its flux: a pixel of the reference is `|J|`
    /// of the frame's, `J` the warp's Jacobian, so the warped star holds `F_frame/|J|`.
    pub(crate) fn of(
        reference: &StarPhotometry,
        frame: &StarPhotometry,
        registration: &RegistrationResult,
    ) -> Option<ArrayVec<Self, 3>> {
        let pairs = || {
            registration.matches().iter().filter_map(|star_match| {
                let theirs = &reference.stars[star_match.idxs.reference];
                let ours = &frame.stars[star_match.idxs.target];
                let area = registration.warp().jacobian(theirs.pos).determinant().abs();
                Some((theirs.fluxes.as_ref()?, ours.fluxes.as_ref()?, area))
            })
        };
        let channels = pairs().next()?.0.len();
        let mut ratios = Vec::with_capacity(registration.matches().len());
        let measured: ArrayVec<Option<Self>, 3> = (0..channels)
            .map(|channel| {
                ratios.clear();
                ratios.extend(pairs().filter_map(|(theirs, ours, area)| {
                    LogRatio::of(theirs[channel], ours[channel], area)
                }));
                Self::of_ratios(&mut ratios)
            })
            .collect();
        let best = measured
            .iter()
            .flatten()
            .copied()
            .min_by(|a, b| a.relative_error.total_cmp(&b.relative_error))?;
        Some(measured.iter().map(|own| own.unwrap_or(best)).collect())
    }

    /// The gain of `ratios`: their median, each weighed by the inverse of its scatter, which is the
    /// least absolute deviation's own weight. A pair scatters by its fluxes' noise and by what the
    /// pairs share beyond it, a flat's error or a PSF that changes over the frame, found as the
    /// excess of their spread; without it a few bright stars, whose own noise is a thousandth,
    /// would decide alone.
    fn of_ratios(ratios: &mut [LogRatio]) -> Option<Self> {
        if ratios.len() < MIN_PAIRS {
            return None;
        }
        let mut column: Vec<f64> = ratios.iter().map(|ratio| ratio.value).collect();
        let spread = MedianMad::of_mut(&mut column).sigma();
        column.clear();
        column.extend(ratios.iter().map(|ratio| ratio.variance));
        let excess = (spread * spread - MedianMad::of_mut(&mut column).median).max(0.0);
        ratios.sort_unstable_by(|a, b| a.value.total_cmp(&b.value));
        let precision = |ratio: &LogRatio| 1.0 / (ratio.variance + excess);
        let half: f64 = ratios
            .iter()
            .map(|ratio| precision(ratio).sqrt())
            .sum::<f64>()
            / 2.0;
        let mut below = 0.0;
        let median = ratios
            .iter()
            .find(|ratio| {
                below += precision(ratio).sqrt();
                below >= half
            })
            .expect("the weights add up to twice their half");
        Some(Self {
            gain: median.value.libm_exp() as f32,
            relative_error: MEDIAN_ERROR / ratios.iter().map(precision).sum::<f64>().sqrt(),
        })
    }
}

impl LogRatio {
    fn of(theirs: StarFlux, ours: StarFlux, area: f64) -> Option<Self> {
        let measured = |star: StarFlux| star.flux >= MIN_SNR * star.sigma && star.sigma > 0.0;
        (measured(theirs) && measured(ours)).then(|| Self {
            value: (theirs.flux * area / ours.flux).libm_ln(),
            variance: (theirs.sigma / theirs.flux).libm_powi(2)
                + (ours.sigma / ours.flux).libm_powi(2),
        })
    }
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use glam::{DVec2, Vec2};
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::combine::normalization::star_gain::{LogRatio, MIN_PAIRS, StarGain};
    use crate::frame::admitted::Admitted;
    use crate::image::linear_image::LinearImage;
    use crate::internals::assertions::assert_close;
    use crate::internals::synthetic::patterns;
    use crate::internals::synthetic::sky_field::{GaussianStars, Sky, SkyField};
    use crate::internals::synthetic::transforms;
    use crate::math::fwhm;
    use crate::math::statistics::median_mad::MedianMad;
    use crate::registration::match_idxs::MatchIdxs;
    use crate::registration::registration_result::{RegistrationResult, StarMatch};
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;
    use crate::star_detection::centroid::star_photometry::StarPhotometry;

    /// How a frame sees the field: the FWHM of its stars, a transparency a channel, its sky, its
    /// noise, and the width of a reference's pixel in its own.
    #[derive(Debug, Clone, Copy)]
    struct Exposure {
        fwhm: f32,
        transparencies: [f32; 3],
        sky: f32,
        noise: f32,
        scale: f64,
    }

    const REFERENCE: Exposure = Exposure {
        fwhm: 3.0,
        transparencies: [1.0; 3],
        sky: 0.1,
        noise: 5e-4,
        scale: 1.0,
    };

    /// `count` stars 40 px apart in rows of 5, of fluxes 4 to 8.
    fn field(count: usize) -> Vec<(DVec2, f32)> {
        (0..count)
            .map(|idx| {
                let at = DVec2::new((idx % 5) as f64, (idx / 5) as f64) * 40.3 + 40.0;
                (at, 4.0 + (idx % 5) as f32)
            })
            .collect()
    }

    impl Exposure {
        #[expect(clippy::cast_sign_loss, reason = "a scale is positive")]
        fn measure(self, stars: &[(DVec2, f32)], seed: u64) -> StarPhotometry {
            let sigma = fwhm::to_sigma(self.fwhm);
            let side = (240.0 * self.scale) as usize;
            let poss: Vec<DVec2> = stars.iter().map(|&(at, _)| at * self.scale).collect();
            let channels = self.transparencies.map(|transparency| {
                let peak = |flux: f32| {
                    flux * transparency * (self.scale * self.scale) as f32
                        / (std::f32::consts::TAU * sigma * sigma)
                };
                let peaks: Vec<(Vec2, f32)> = poss
                    .iter()
                    .zip(stars)
                    .map(|(at, &(_, flux))| (at.as_vec2(), peak(flux)))
                    .collect();
                let sky = Sky {
                    level: self.sky,
                    noise: None,
                    clamp: false,
                };
                let field = GaussianStars {
                    sigma,
                    peaks: &peaks,
                };
                let mut pixels = SkyField::render(USize2::new(side, side), sky, field).pixels;
                patterns::add_gaussian_noise(pixels.pixels_mut(), self.noise, seed);
                pixels.into_vec()
            });
            let image = LinearImage::from_planar_channels(
                PlanarDesc::new((side, side), ChannelLayout::Rgb),
                channels,
            );
            let stars = transforms::poss_to_stars(&poss, self.fwhm);
            let stats = Admitted::measure(&image).stats;
            StarPhotometry::measure(&image, &stats, &stars, self.fwhm)
        }
    }

    /// The gains of a field of `count` stars seen as `exposure` onto it seen as [`REFERENCE`], under
    /// the registration that pairs them.
    fn gains(exposure: Exposure, count: usize) -> Option<Vec<StarGain>> {
        let stars = field(count);
        let warp = WarpTransform::from(Transform::similarity(DVec2::ZERO, 0.0, exposure.scale));
        let matches = (0..count)
            .map(|idx| StarMatch {
                idxs: MatchIdxs {
                    reference: idx,
                    target: idx,
                },
                residual: 0.0,
            })
            .collect();
        StarGain::of(
            &REFERENCE.measure(&stars, 1),
            &exposure.measure(&stars, 2),
            &RegistrationResult::new(warp, matches),
        )
        .map(|gains| gains.into_iter().collect())
    }

    /// The gain is the transparencies' ratio, whatever the seeing, the sky, the channel or the
    /// pixels' scale. A star of flux 4 over an aperture of 1.75 FWHM, 87 px at FWHM 3 and 170 at
    /// 4.2, scatters by `5·10⁻⁴·√A` = 0.0047 and, over a flux of 2.8, 0.0065: 0.26% a pair at the
    /// most, 0.07% for the median of 20, and the gains hold to 0.4%, five times that and the
    /// profile's own share outside the circle.
    ///
    /// - FWHM 3 and 4.2 at transparency 0.7 over twice the sky: 1/0.7, where bright pixels' ratio
    ///   reads twice that at the cores.
    /// - Channels at 1, 0.8 and 0.6: 1, 1.25 and 1.667.
    /// - A frame of 1.5 times the scale spreads a star over 2.25 times its pixels, each as bright:
    ///   1, as the warp keeps each pixel's value.
    #[test]
    fn a_gain_is_the_ratio_of_transparencies() {
        for (label, exposure, expected) in [
            (
                "seeing",
                Exposure {
                    fwhm: 4.2,
                    transparencies: [0.7; 3],
                    sky: 0.2,
                    ..REFERENCE
                },
                [1.0 / 0.7; 3],
            ),
            (
                "channels",
                Exposure {
                    transparencies: [1.0, 0.8, 0.6],
                    ..REFERENCE
                },
                [1.0, 1.0 / 0.8, 1.0 / 0.6],
            ),
            (
                "scale",
                Exposure {
                    fwhm: 4.5,
                    scale: 1.5,
                    ..REFERENCE
                },
                [1.0; 3],
            ),
        ] {
            let gains = gains(exposure, 20).unwrap();
            for (channel, (gain, expected)) in gains.iter().zip(expected).enumerate() {
                assert_close!(
                    gain.gain,
                    expected,
                    0.004 * expected,
                    "{label}, channel {channel}"
                );
                assert!(gain.relative_error < 0.004, "{label}: {gain:?}");
            }
        }
    }

    /// Ten pairs give a gain and nine none.
    #[test]
    fn too_few_measured_pairs_give_no_gain() {
        assert!(gains(REFERENCE, 10).is_some());
        assert!(gains(REFERENCE, 9).is_none());
    }

    /// A channel whose noise leaves its stars under SNR 20 takes the gain of the channel that
    /// measured its own best: a flux of 4 to 8 at 0.1 over the 0.0047 of the others' is at most
    /// 170, and measures its own, and at 0.01 at most 17. Green, at half red's flux over the same
    /// noise, measures its own worse than red. With no channel measured there is no gain.
    #[test]
    fn a_channel_without_measured_stars_takes_the_best_measured_gain() {
        let seen = |transparencies| {
            gains(
                Exposure {
                    transparencies,
                    ..REFERENCE
                },
                20,
            )
        };
        let own = seen([0.8, 0.4, 0.1]).unwrap();
        assert_ne!(own[2], own[0]);
        assert_ne!(own[2], own[1]);
        let borrowed = seen([0.8, 0.4, 0.01]).unwrap();
        assert!(borrowed[0].relative_error < borrowed[1].relative_error);
        assert_eq!(borrowed[..2], own[..2]);
        assert_eq!(borrowed[2], borrowed[0]);
        assert!(seen([0.01; 3]).is_none());
    }

    /// Eleven logarithms from −0.05 to 0.05, the last a star so bright its own noise is a
    /// hundred-thousandth: what the pairs scatter beyond their noise weighs them alike, so the
    /// median is the middle one, a gain of 1, and its error that of eleven such pairs. By their
    /// own noise alone the bright star would hold 0.97 of the weight and give 1.05.
    #[test]
    fn one_bright_star_does_not_decide_a_gain() {
        let values = || (0..11).map(|idx| f64::from(idx - 5) * 0.01);
        let mut ratios: Vec<LogRatio> = values()
            .map(|value| LogRatio {
                value,
                variance: if value > 0.045 { 1e-10 } else { 1e-5 },
            })
            .collect();
        let gain = StarGain::of_ratios(&mut ratios).unwrap();
        assert_eq!(gain.gain, 1.0);
        let spread = MedianMad::of_mut(&mut values().collect::<Vec<f64>>()).sigma();
        let median_error = (std::f64::consts::PI / 2.0).sqrt() * spread / 11.0_f64.sqrt();
        assert_close!(gain.relative_error, median_error, 1e-3 * median_error);
        assert!(StarGain::of_ratios(&mut ratios[..MIN_PAIRS - 1]).is_none());
    }
}
