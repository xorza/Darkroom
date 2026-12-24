//! [`StarPhotometry`]: the flux of a frame's stars in each of its channels, on its own pixels.

use arrayvec::ArrayVec;
use common::par;
use glam::{DVec2, USizeVec2};
use rayon::prelude::*;

use crate::bit_buffer2::BitBuffer2;
use crate::frame::frame_stats::FrameStats;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::image::masked_plane::MaskedPlane;
use crate::star_detection::centroid::circular_aperture::CircularAperture;
use crate::star_detection::centroid::measure_grid::{APERTURE_FWHM, AnnulusRadii};
use crate::star_detection::centroid::stamp_bg::StampBg;
use crate::star_detection::centroid::star_noise::StarNoise;
use crate::star_detection::star::Star;

/// The light of a frame's stars, an entry a star of its catalog, in the catalog's order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StarPhotometry {
    pub(crate) stars: Vec<MeasuredStar>,
}

/// One star's light. Its aperture is a multiple of the frame's own FWHM, so it holds the same share
/// of a star's light in every frame, whatever the seeing, and two frames' fluxes of one star are in
/// the ratio of their transparencies.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeasuredStar {
    pub(crate) pos: DVec2,
    /// A flux a channel; `None` for a saturated star, or one whose aperture leaves the frame or
    /// lies beside a pixel that holds no measurement.
    pub(crate) fluxes: Option<ArrayVec<StarFlux, 3>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StarFlux {
    pub(crate) flux: f64,
    /// Its standard error, by the CCD equation.
    pub(crate) sigma: f64,
}

impl StarPhotometry {
    /// `stars` of `image`, whose own statistics are `stats`, over circles of 1.75 times their
    /// median FWHM, each above the median of the annulus about it.
    pub(crate) fn measure(
        image: &LinearImage,
        stats: &FrameStats,
        stars: &[Star],
        median_fwhm: f32,
    ) -> Self {
        debug_assert!(median_fwhm > 0.0, "a FWHM of {median_fwhm} px");
        let unmeasured = image
            .flags()
            .filter(|flags| flags.contains(QualityFlags::UNMEASURED))
            .map(|flags| {
                let mut mask = BitBuffer2::new_default(image.desc().size());
                mask.fill_from_predicate(|idx| flags.at(idx).intersects(QualityFlags::UNMEASURED));
                mask
            });
        // A demosaiced channel's sum averages its color's photosites alone.
        let shares = image
            .metadata
            .derived
            .mosaic_noise()
            .map_or([1.0; 3], |noise| noise.photosite_shares);
        let radius = f64::from(median_fwhm * APERTURE_FWHM);
        #[expect(clippy::cast_sign_loss, reason = "a radius is positive")]
        let whole_radius = radius.ceil() as usize;
        let frame = Aperture {
            image,
            unmeasured: unmeasured.as_ref(),
            noise: (0..image.channel_count())
                .map(|channel| StarNoise {
                    bg_sigma: f64::from(stats.slot_noise(channel))
                        / f64::from(shares[channel]).sqrt(),
                    electrons_per_unit: stats.electrons_per_unit.map(f64::from),
                })
                .collect(),
            radius,
            reach: whole_radius + 1,
            annulus: AnnulusRadii::enclosing(f64::from(median_fwhm), whole_radius),
        };
        Self {
            stars: par::iter(stars)
                .map(|star| MeasuredStar {
                    pos: star.pos,
                    fluxes: if star.saturated {
                        None
                    } else {
                        frame.fluxes(star.pos)
                    },
                })
                .collect(),
        }
    }
}

/// The aperture every star of a frame is measured through.
#[derive(Debug)]
struct Aperture<'a> {
    image: &'a LinearImage,
    unmeasured: Option<&'a BitBuffer2>,
    noise: ArrayVec<StarNoise, 3>,
    radius: f64,
    /// Every pixel the circle touches is within this many of its centre's own, on either axis.
    reach: usize,
    annulus: AnnulusRadii,
}

impl Aperture<'_> {
    fn fluxes(&self, pos: DVec2) -> Option<ArrayVec<StarFlux, 3>> {
        let reach = self.reach;
        let size = self.image.desc().size();
        let centre = pos.round();
        let within =
            |at: f64, extent: usize| at >= reach as f64 && at + (reach as f64) < extent as f64;
        if !within(centre.x, size.width) || !within(centre.y, size.height) {
            return None;
        }
        let centre = centre.as_usizevec2();
        if self
            .unmeasured
            .is_some_and(|mask| mask.any_in_square(centre, reach))
        {
            return None;
        }
        self.noise
            .iter()
            .enumerate()
            .map(|(channel, noise)| {
                let plane = MaskedPlane {
                    pixels: self.image.channel(channel),
                    mask: self.unmeasured,
                };
                let sky = StampBg::measure(plane, pos, self.annulus)?;
                Some(self.flux(plane, centre, pos, sky, *noise))
            })
            .collect()
    }

    fn flux(
        &self,
        plane: MaskedPlane<'_>,
        centre: USizeVec2,
        pos: DVec2,
        sky: StampBg,
        noise: StarNoise,
    ) -> StarFlux {
        let circle = CircularAperture {
            centre: pos,
            radius: self.radius,
        };
        let reach = self.reach;
        let columns = centre.x - reach..=centre.x + reach;
        let (mut flux, mut area) = (0.0, 0.0);
        for y in centre.y - reach..=centre.y + reach {
            let row = &plane.pixels.row(y)[columns.clone()];
            for (x, &sample) in columns.clone().zip(row) {
                let overlap = circle.overlap(x as f64, y as f64);
                flux += overlap * f64::from(sample - sky.offset);
                area += overlap;
            }
        }
        StarFlux {
            flux,
            sigma: noise.flux_variance(flux, area, Some(sky.samples)).sqrt(),
        }
    }
}

#[cfg(test)]
mod tests {
    use common::{Buffer2, USize2};
    use glam::DVec2;
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::frame::admitted::Admitted;
    use crate::frame::frame_stats::FrameStats;
    use crate::image::flags::pixel_flags::PixelFlags;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::linear_image::LinearImage;
    use crate::image::metadata::bg_split::BgSplit;
    use crate::internals::assertions::assert_close;
    use crate::internals::synthetic::star_profiles::{StarProfile, SyntheticStar};
    use crate::math::fwhm;
    use crate::star_detection::centroid::star_photometry::StarPhotometry;
    use crate::star_detection::star::Star;

    const SIDE: usize = 64;
    const FWHM: f32 = 4.0;

    /// The statistics of `image`, its background noise `sigma` and its gain 1000 electrons a unit.
    fn stats(image: &LinearImage, sigma: f32) -> FrameStats {
        let mut stats = Admitted::measure(image).stats;
        for bg in &mut stats.bg {
            *bg = BgSplit::of_sigma(sigma);
        }
        stats.electrons_per_unit = Some(1000.0);
        stats
    }

    /// A star's flux is its light in a circle of 1.75 FWHM above the sky about it: of a Gaussian's
    /// `2πσ²·peak` all but `exp(−4·ln 2·1.75²)` = 2·10⁻⁴, on any sky and in each channel. Its noise
    /// is the CCD equation's: the sky's over the circle's π·7² = 153.9 px, that of the sky's own
    /// level, `π/2` times a mean's as it is the median of the ring's 904 px between radii 17 and 24,
    /// and the star's photons, 1000 a unit: `10⁻⁴·49π·(1 + (π/2)·49π/904) + flux/1000`, the factor
    /// 1.267484. The tolerance is the f32 σ's rounding.
    #[test]
    fn a_flux_is_the_light_in_its_aperture() {
        let pos = DVec2::new(31.3, 32.6);
        let sigma = fwhm::to_sigma(FWHM);
        let star = |peak: f32, sky: f32| {
            SyntheticStar::new(pos.as_vec2(), peak, StarProfile::gaussian(sigma))
                .stamp(USize2::new(SIDE, SIDE), sky)
                .into_vec()
        };
        let image = LinearImage::from_planar_channels(
            PlanarDesc::new((SIDE, SIDE), ChannelLayout::Rgb),
            [star(0.5, 0.1), star(0.25, 0.0), star(0.125, 0.7)],
        );
        let measured = StarPhotometry::measure(
            &image,
            &stats(&image, 0.01),
            &[Star::at(pos).with_fwhm(FWHM)],
            FWHM,
        );
        assert_eq!(measured.stars.len(), 1);
        assert_eq!(measured.stars[0].pos, pos);
        let fluxes = measured.stars[0].fluxes.as_ref().unwrap();
        for (star, peak) in fluxes.iter().zip([0.5, 0.25, 0.125]) {
            let flux = std::f64::consts::TAU * f64::from(sigma * sigma) * peak;
            assert_close!(star.flux, flux, 5e-4 * flux);
            let area = std::f64::consts::PI * 49.0;
            let sky = 1e-4 * area * (1.0 + std::f64::consts::FRAC_PI_2 * area / 904.0);
            let variance = sky + star.flux / 1000.0;
            assert_close!(star.sigma * star.sigma, variance, 1e-6 * variance);
        }
    }

    /// The aperture of FWHM 4 reaches 7 px, so a star is measured from the 8th pixel in, and no
    /// nearer to a pixel of no measurement: a clipped one or one of no data. A repaired defect
    /// holds a value and leaves its star in. A saturated star is left out, and keeps its place.
    #[test]
    fn a_star_with_no_whole_aperture_has_no_flux() {
        let desc = PlanarDesc::new((SIDE, SIDE), ChannelLayout::Mono);
        let plain = || {
            let sky = Buffer2::new_filled(desc.size(), 0.1);
            LinearImage::from_interleaved(desc, sky.into_vec())
        };
        let measured = |image: &LinearImage, star: Star| {
            let stars = [star, Star::at(DVec2::splat(32.0))];
            let photometry = StarPhotometry::measure(image, &stats(image, 0.01), &stars, FWHM);
            assert_eq!(photometry.stars.len(), 2);
            photometry.stars[0].fluxes.is_some()
        };
        let at = |x: f64, y: f64| Star::at(DVec2::new(x, y));
        for (x, y, whole) in [
            (8.0, 30.0, true),
            (7.4, 30.0, false),
            (30.0, 7.4, false),
            (55.4, 30.0, true),
            (55.6, 30.0, false),
            (30.0, 55.6, false),
        ] {
            assert_eq!(measured(&plain(), at(x, y)), whole, "{x} {y}");
        }

        let mut saturated = at(30.0, 30.0);
        saturated.saturated = true;
        assert!(!measured(&plain(), saturated));

        for (flag, distance, whole) in [
            (QualityFlags::NO_DATA, 8, false),
            (QualityFlags::SATURATED, 8, false),
            (QualityFlags::NO_DATA, 9, true),
            (QualityFlags::REPAIRED, 0, true),
        ] {
            let mut image = plain();
            image.set_flags(PixelFlags::from_fn(desc.size(), |idx| {
                if idx == 20 * SIDE + 20 + distance {
                    flag
                } else {
                    QualityFlags::default()
                }
            }));
            assert_eq!(
                measured(&image, at(20.0, 20.0)),
                whole,
                "{flag:?} {distance}"
            );
        }
    }
}
