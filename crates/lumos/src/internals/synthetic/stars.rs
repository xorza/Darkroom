//! A clean [`Star`] and the setters a fixture shapes it with.

use glam::DVec2;

use crate::star_detection::roundness::Roundness;
use crate::star_detection::star::Star;

impl Star {
    /// A clean star at `pos`, the base every test fixture builds on. The defaults clear every
    /// [`FilterConfig`](crate::star_detection::star_detection_config::filter_config::FilterConfig)
    /// default with room to spare, so any rejection a test observes is the one it asked for.
    pub(crate) const fn at(pos: DVec2) -> Self {
        Self {
            pos,
            pos_sigma: 0.01,
            flux: 100.0,
            fwhm: 3.0,
            eccentricity: 0.1,
            snr: 50.0,
            peak: 0.5,
            saturated: false,
            sharpness: 0.3,
            roundness: Roundness {
                ground: 0.0,
                sround: 0.0,
            },
        }
    }

    pub(crate) const fn with_pos(mut self, pos: DVec2) -> Self {
        self.pos = pos;
        self
    }

    pub(crate) const fn with_flux(mut self, flux: f32) -> Self {
        self.flux = flux;
        self
    }

    pub(crate) const fn with_fwhm(mut self, fwhm: f32) -> Self {
        self.fwhm = fwhm;
        self
    }

    pub(crate) const fn with_eccentricity(mut self, eccentricity: f32) -> Self {
        self.eccentricity = eccentricity;
        self
    }

    pub(crate) const fn with_snr(mut self, snr: f32) -> Self {
        self.snr = snr;
        self
    }

    pub(crate) const fn with_peak(mut self, peak: f32) -> Self {
        self.peak = peak;
        self
    }

    pub(crate) const fn with_saturated(mut self, saturated: bool) -> Self {
        self.saturated = saturated;
        self
    }

    pub(crate) const fn with_sharpness(mut self, sharpness: f32) -> Self {
        self.sharpness = sharpness;
        self
    }

    pub(crate) const fn with_roundness(mut self, roundness: Roundness) -> Self {
        self.roundness = roundness;
        self
    }
}
