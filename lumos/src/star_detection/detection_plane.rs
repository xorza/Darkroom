//! [`DetectionPlane`]: the plane detection thresholds and deblends, with the noise measured on it.

use common::Buffer2;

use crate::bg_mesh::mesh_workspace::MeshParams;
use crate::bit_buffer2::BitBuffer2;
use crate::image::masked_plane::MaskedPlane;
use crate::scratch_pool::Pooled;
use crate::star_detection::bg::sky_noise::SkyNoise;
use crate::star_detection::convolution::filter_kernels::MatchedFilter;
use crate::star_detection::detection_filter::{DetectionFilter, FilterSource, Prefilter};
use crate::star_detection::resources::DetectionResources;
use crate::star_detection::star_detection_config::bg_config::BgConfig;
use crate::star_detection::threshold_mask::threshold_params::ThresholdParams;

/// The plane the threshold and both deblenders read, with the noise measured on it: the residual
/// of the measurement plane, median-filtered when the frame was demosaiced, then matched-filtered
/// when a FWHM is known.
///
/// Both filters correlate neighbouring pixels, so the σ of their output is not the input's σ
/// scaled as for white noise: the matched filter on a median-filtered demosaiced plane leaves 2.2
/// to 2.6 times the σ that scaling predicts, at filter FWHM 2.5 to 6. The mesh measures the σ the
/// filtered plane has, which holds under any correlation. SEP thresholds the filtered values, and
/// photutils deblends the convolved data.
#[derive(Debug)]
pub(crate) struct DetectionPlane {
    pub(crate) values: Pooled<Buffer2<f32>>,
    pub(crate) noise: SkyNoise,
}

/// How a detection plane is filtered, and how its noise is measured.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlaneSpec<'a> {
    pub(crate) prefilter: Prefilter,
    pub(crate) matched: Option<MatchedFilter>,
    /// The pixels left out of the noise: the ones with no data, and the sources once they are
    /// known.
    pub(crate) mask: Option<&'a BitBuffer2>,
    /// The mesh the noise is measured by.
    pub(crate) bg: &'a BgConfig,
    /// The σ of the quantization of the plane before its filters, 0 where nothing states one: the
    /// floor of its noise.
    pub(crate) quantization_sigma: f32,
}

impl PlaneSpec<'_> {
    /// The mesh the plane is measured by before its filters.
    pub(super) const fn unfiltered_mesh(&self) -> MeshParams {
        self.bg.mesh_params(self.quantization_sigma)
    }

    /// The mesh the filtered plane is measured by. A matched filter averages the steps away with
    /// the noise, so their σ floors the plane it leaves unfiltered alone.
    const fn filtered_mesh(&self) -> MeshParams {
        match self.matched {
            None => self.unfiltered_mesh(),
            Some(_) => self.bg.mesh_params(0.0),
        }
    }
}

impl DetectionPlane {
    /// `source` through the filters `spec` names into a plane from `resources`, and its noise
    /// measured.
    pub(super) fn filtered(
        source: FilterSource<'_>,
        spec: PlaneSpec<'_>,
        resources: &mut DetectionResources,
    ) -> Self {
        let mut values = resources.acquire_f32();
        DetectionFilter {
            prefilter: spec.prefilter,
            matched: spec.matched.map(|filter| resources.kernels.matched(filter)),
        }
        .run(source, &mut values, &resources.bands);
        let noise = SkyNoise::measure(
            MaskedPlane {
                pixels: &values,
                mask: spec.mask,
            },
            spec.filtered_mesh(),
            &resources.surfaces,
            &mut resources.bg,
        );
        Self { values, noise }
    }

    /// The threshold `sigma` of the plane's own noise, held to its floor.
    pub(super) const fn threshold_params(&self, sigma: f32) -> ThresholdParams {
        ThresholdParams {
            sigma,
            min_noise: self.noise.floor,
        }
    }

    /// Fill `mask` with the pixels above [`Self::threshold_params`] at `sigma`.
    pub(crate) fn threshold(&self, sigma: f32, mask: &mut BitBuffer2) {
        self.threshold_params(sigma)
            .fill_mask(&self.values, &self.noise.noise, mask);
    }
}
