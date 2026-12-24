//! [`StarNoise`]: the noise of one star's pixels, by the CCD equation.

use crate::math::statistics::median_variance::median_variance_factor;

/// What turns the sky's σ at a star into the noise of its pixels, one for a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NoiseScale {
    /// The electrons one unit of a star's flux on the measured plane stands for, where the frame or
    /// the config states a gain.
    pub(crate) electrons_per_unit: Option<f64>,
    /// How much further a sum of the plane's pixels scatters than independent pixels of the sky's
    /// σ would, at least 1: a demosaic spreads each photosite's noise over its neighbours, which
    /// lowers a pixel's σ and not a star's.
    pub(crate) correlation: f64,
}

impl NoiseScale {
    pub(super) fn at(self, sky_sigma: f32) -> StarNoise {
        StarNoise {
            bg_sigma: f64::from(sky_sigma) * self.correlation,
            electrons_per_unit: self.electrons_per_unit,
        }
    }
}

/// The variance of a pixel of one star's stamp at `signal` above the local sky (Merline & Howell
/// 1995): `σ_B² + max(signal, 0)/G`, with `σ_B` the background's σ measured on the frame, as a sum
/// of pixels carries it ([`NoiseScale`]), and `G` the electrons per unit of the samples, when
/// known. The measured σ already holds the read noise, the dark current and the sky's photons; only
/// the star's own photons are added. In f64, which holds the square of a σ at the frame's floor in
/// any domain.
#[derive(Debug, Clone, Copy)]
pub(super) struct StarNoise {
    pub(super) bg_sigma: f64,
    pub(super) electrons_per_unit: Option<f64>,
}

impl StarNoise {
    pub(super) fn variance(self, signal: f64) -> f64 {
        let bg = self.bg_sigma * self.bg_sigma;
        match self.electrons_per_unit {
            Some(electrons) => bg + signal.max(0.0) / electrons,
            None => bg,
        }
    }

    /// The variance of `flux` summed over `pixels`, an aperture's area, its sky measured from
    /// `sky_samples` of them when it was: `F/G + n·σ_B²·(1 + f(n_B)·n/n_B)`, the last factor the
    /// error the sky's own estimate carries into every summed pixel alike (Merline & Howell), a
    /// median's, `f` times a mean's ([`median_variance_factor`]). The few samples its clip takes from
    /// clean sky are not counted. A sky from the global map, measured from thousands of samples per
    /// tile, adds no term.
    pub(super) fn flux_variance(self, flux: f64, pixels: f64, sky_samples: Option<usize>) -> f64 {
        let n = pixels;
        let sky_error = sky_samples.map_or(0.0, |samples| {
            median_variance_factor(samples) * n / samples as f64
        });
        let bg = n * self.bg_sigma * self.bg_sigma * (1.0 + sky_error);
        let source = self
            .electrons_per_unit
            .map_or(0.0, |electrons| flux.max(0.0) / electrons);
        bg + source
    }

    /// The SNR of `flux`: over the square root of its [`Self::flux_variance`].
    pub(super) fn snr(self, flux: f64, pixels: f64, sky_samples: Option<usize>) -> f64 {
        flux / self.flux_variance(flux, pixels, sky_samples).sqrt()
    }
}

#[cfg(feature = "internals")]
mod internals {
    use crate::star_detection::centroid::star_noise::StarNoise;

    impl StarNoise {
        /// The sky's noise alone.
        pub(crate) const fn white(bg_sigma: f64) -> Self {
            Self {
                bg_sigma,
                electrons_per_unit: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::star_detection::centroid::star_noise::{NoiseScale, StarNoise};

    /// The sky's σ is raised by the correlation, 0.5 · 3 = 1.5, and the gain goes on as it is.
    #[test]
    fn a_noise_scale_raises_the_sky_alone() {
        let scale = NoiseScale {
            electrons_per_unit: Some(1000.0),
            correlation: 3.0,
        };
        let noise = scale.at(0.5);
        assert_eq!(noise.bg_sigma, 1.5);
        assert_eq!(noise.electrons_per_unit, Some(1000.0));
    }

    /// Flux 2 over 4 pixels of σ 0.02: background-limited, 2/√(4·0.0004) = 50. With 1000 electrons
    /// per unit the source adds 2/1000: 2/√0.0036 = 33.33. Its sky from 16 samples raises the
    /// background term by 1 + 1.446003651·4/16, the median's factor at 16:
    /// 2/√(0.0016·1.361500913 + 0.002) = 30.940328. A pixel's variance at signal 0.5
    /// is 0.0004 + 0.0005, and below the sky the background's alone.
    #[test]
    fn the_ccd_equation_counts_each_term_once() {
        let bg = StarNoise::white(0.02);
        assert!((bg.snr(2.0, 4.0, None) - 50.0).abs() < 1e-12);
        let gain = StarNoise {
            electrons_per_unit: Some(1000.0),
            ..bg
        };
        assert!((gain.snr(2.0, 4.0, None) - 2.0 / 0.0036f64.sqrt()).abs() < 1e-12);
        assert!((gain.snr(2.0, 4.0, Some(16)) - 30.940_328).abs() < 1e-6);
        assert!((gain.variance(0.5) - 0.0009).abs() < 1e-15);
        assert!((gain.variance(-0.5) - 0.0004).abs() < 1e-15);
    }
}
