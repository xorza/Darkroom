//! The product of a stack: the calibrated, registered, combined image plus the ancillary
//! per-pixel planes that let a downstream tool measure the result rather than only view it.

pub(crate) mod coverage;
pub(crate) mod fits;
pub(crate) mod quality_planes;
pub(crate) mod run_report;
pub(crate) mod weight_plane;

use common::{Buffer2, par};
use rayon::prelude::*;
use std::path::Path;

use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image::quality_map::QualityMap;
use crate::io::error::WriteError;
use crate::io::load_ctx::LoadCtx;
use crate::stack_product::coverage::Coverage;
use crate::stack_product::fits::error::ProductError;
use crate::stack_product::quality_planes::QualityPlanes;
use crate::stack_product::run_report::RunReport;
use crate::stack_product::weight_plane::WeightPlane;

/// A stacked science product, of a statistical combine or of a drizzle.
///
/// A drizzle's samples are its drops, each of one input pixel, weighted by the area it shares with
/// the output pixel. Each plane is `Some` only when requested (see [`QualityPlanes`]) and
/// producible. The weight, inverse variance and dispersion are per channel for a color product,
/// because rejection can keep different samples in each channel, and shared for a monochrome one.
#[derive(Debug)]
pub struct StackProduct {
    pub image: LinearImage,
    /// The share of frames that reached each pixel, in `[0, 1]`, for masking and fill gating.
    ///
    /// A frame counts where its sample cleared the coverage floor, in a drizzle where any of its
    /// drops landed. It does not say how much signal landed (a sliver of a drop reads 1.0); `weight`
    /// does, and drizzle's `min_weight_fraction` gates on it.
    pub coverage: Option<Coverage>,
    /// WHT map: `Σwᵢ` over whatever formed the pixel, with what the frame weights were.
    ///
    /// `Equal` weighting gives unit frame weights, so the sum is the survivor count. `Noise`
    /// weighting gives each frame its inverse noise variance, not normalized, so where no warp
    /// averaged and no flat amplified the samples the sum is the inverse variance of the mean. A
    /// warp's confidence enters the variance, not the weight (see
    /// [`WarpResult`](crate::WarpResult)). `PointSource` divides those by each frame's star width
    /// over the reference's, and is no inverse variance. In a drizzle a drop's weight is its frame's
    /// times the area it shares with the pixel.
    ///
    /// At a mean pixel it is the denominator the image was divided by. A median pixel, of a median
    /// stack or the small-sample fallback, divided by nothing but reads its samples' `Σwᵢ` all the
    /// same, which overstates the median's precision by up to `π/2` under `Noise` weighting.
    pub weight: Option<WeightPlane>,
    /// The inverse variance of each pixel's value, in the image's units to the power −2:
    /// `(Σwᵢ)² / Σwᵢ²·vᵢ` over the samples that formed it. A pixel nothing formed reads 0, no
    /// information; a variance plane would read 0 there too and claim the pixel exact. A pixel
    /// whose noise model is 0 reads `+∞`.
    ///
    /// `vᵢ` is the sample's CCD noise model: the frame's measured background noise, plus the photon
    /// noise of the signal above the sky when the frame states its gain
    /// ([`CombineReport::variance_bg_only`](crate::CombineReport::variance_bg_only) says when one
    /// did not), both scaled by the gain the frame's flat applied at the sample (the read noise
    /// and dark current by its square), carried through normalization and divided by the warp's
    /// confidence. Drizzle correlates noise between neighbouring output pixels (Fruchter & Hook
    /// 2002); this plane is each pixel's own variance, not their covariance, whose sum over a wide
    /// area [`DrizzleReport::noise_correlation`](crate::DrizzleReport::noise_correlation) gives.
    ///
    /// A demosaic correlates it too, and a warp: `vᵢ` is a photosite's noise, of which a demosaiced
    /// pixel holds less and a sum of them more, as many photosites as pixels being counted. For a
    /// sum over an aperture, multiply the summed variance by
    /// [`CombineReport::aperture_variance_ratio`](crate::CombineReport::aperture_variance_ratio).
    /// That leaves out the warp, whose averaging lowers this plane and no sum.
    ///
    /// The samples count as independent, and the noise of the masters every light lost alike is not:
    /// it averages down only where a dither of over a pixel moves it between them, so a stack of
    /// undithered lights is noisier than this plane states, by the factor
    /// [`CalibrationReport::masters_share`](crate::CalibrationReport::masters_share) gives.
    ///
    /// A rejecting mean states the variance of the clipped mean: a clip in a band of σ chooses its
    /// survivors from the data, which costs `1/tv` of their variance as fixed, `tv` a unit normal's
    /// variance truncated to the band, 0.911 at ±2.5σ (Huber, *Robust Statistics*, §3.2). A pixel
    /// the small-sample fallback took by its median states the Gaussian median's `n/(f(n)·v̄)`.
    ///
    /// Absent for median output, which has no exact variance.
    pub inverse_variance: Option<QualityMap>,
    /// The variance of each pixel's value as its surviving samples' scatter shows it, in the
    /// image's units squared: `Σwᵢ(xᵢ − x̄)² / ((n − 1)·Σwᵢ)`, with no noise model.
    ///
    /// Unbiased where each sample's variance is inversely proportional to its weight (as `Noise`
    /// weighting makes it at the sky where no warp averaged and no flat amplified the samples),
    /// and with equal weights the squared standard error of the mean. It checks
    /// [`Self::inverse_variance`], whose reciprocal it estimates: where the two disagree beyond the
    /// scatter of a scatter, the noise model or the frames are off. A clip in a band of σ leaves
    /// survivors that scatter as a Gaussian truncated to the band, `σ²·tv`, and its mean's
    /// variance is `1/tv` above theirs, so the sum of squares is divided by `tv²`, as
    /// [`Self::inverse_variance`] states; trim and GESD cut by rank and by test, and read below
    /// the variance of their mean. NaN where fewer than two samples survive, and at a pixel the
    /// small-sample fallback took by its median.
    ///
    /// Absent for median output, and unless asked for.
    pub dispersion: Option<QualityMap>,
    /// The sensor pattern every frame shared, for a stack of undemosaiced sensor frames.
    pub cfa_type: Option<CfaType>,
    /// What the combine decided on its own: samples left out for their flags, and flagged ones
    /// it had to keep.
    pub report: RunReport,
}

/// What each quality plane holds at one pixel.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PixelQuality {
    pub(crate) coverage: f32,
    pub(crate) weight: f32,
    pub(crate) inverse_variance: f32,
    pub(crate) dispersion: f32,
}

impl PixelQuality {
    /// A pixel nothing measured. Its dispersion is NaN because 0 claims samples that agree
    /// exactly.
    pub(crate) const UNMEASURED: Self = Self {
        coverage: 0.0,
        weight: 0.0,
        inverse_variance: 0.0,
        dispersion: f32::NAN,
    };
}

impl StackProduct {
    /// The product a FITS file at `path` holds, as [`Self::write_fits`] wrote it.
    pub fn read_fits(path: impl AsRef<Path>, ctx: &LoadCtx) -> Result<Self, ProductError> {
        let path = path.as_ref();
        ctx.check_cancelled(path)?;
        fits::load(path, ctx)
    }

    /// Write the product to `path` as one checksummed FITS file that astropy's `CCDData.read`
    /// loads: the image as [`LinearImage::write_fits`] writes it, `NO_DATA` pixels as `MASK`,
    /// inverse variance as `UNCERT`, and coverage, weight and dispersion as `COVERAGE`, `WEIGHT`
    /// and `DISPERSION`.
    pub fn write_fits(&self, path: impl AsRef<Path>) -> Result<(), WriteError> {
        fits::save(path.as_ref(), self)
    }

    /// Drop each plane `planes` does not ask for, and what the report says of it.
    pub(crate) fn keep(&mut self, planes: QualityPlanes) {
        if !planes.coverage {
            self.coverage = None;
        }
        if !planes.weight {
            self.weight = None;
        }
        if !planes.inverse_variance {
            self.inverse_variance = None;
            self.report.combine.variance_bg_only = false;
        }
        if !planes.dispersion {
            self.dispersion = None;
        }
    }

    /// Hold every pixel of each channel that `empty(channel, idx)` names at `fill_value`, and each
    /// quality plane there at [`PixelQuality::UNMEASURED`]. A plane every channel shares holds none
    /// only where no channel does. A pixel with any channel filled is flagged
    /// [`QualityFlags::NO_DATA`], as the combine flags one any channel of which no frame reached
    /// (see [`PixelFlags`]).
    pub(crate) fn fill_where(
        &mut self,
        empty: impl Fn(usize, usize) -> bool + Sync,
        fill_value: f32,
    ) {
        let channels = self.image.channel_count();
        let fill = |plane: &mut [f32], channel: Option<usize>, value: f32| {
            par::iter_mut(plane).enumerate().for_each(|(idx, sample)| {
                let filled = match channel {
                    Some(channel) => empty(channel, idx),
                    None => (0..channels).all(|channel| empty(channel, idx)),
                };
                if filled {
                    *sample = value;
                }
            });
        };
        for channel in 0..channels {
            fill(
                self.image
                    .channel_mut(channel, Edit::KeepsScale)
                    .pixels_mut(),
                Some(channel),
                fill_value,
            );
        }
        let unmeasured = PixelQuality::UNMEASURED;
        let size = self.image.desc().size();
        // A full coverage filled anywhere becomes the plane it stood for.
        if matches!(self.coverage, Some(Coverage::Full))
            && (0..size.pixel_count()).any(|idx| (0..channels).all(|channel| empty(channel, idx)))
        {
            self.coverage = Some(Coverage::PerPixel(QualityMap::Shared(Buffer2::new_filled(
                size, 1.0,
            ))));
        }
        let coverage = match &mut self.coverage {
            Some(Coverage::PerPixel(map)) => Some(map),
            Some(Coverage::Full) | None => None,
        };
        let maps = [
            (coverage, unmeasured.coverage),
            (
                self.weight.as_mut().map(|weight| &mut weight.map),
                unmeasured.weight,
            ),
            (self.inverse_variance.as_mut(), unmeasured.inverse_variance),
            (self.dispersion.as_mut(), unmeasured.dispersion),
        ];
        for (map, value) in maps {
            match map {
                Some(QualityMap::Shared(plane)) => fill(plane.pixels_mut(), None, value),
                Some(QualityMap::PerChannel(planes)) => {
                    for (channel, plane) in planes.iter_mut().enumerate() {
                        fill(plane.pixels_mut(), Some(channel), value);
                    }
                }
                None => {}
            }
        }
        let filled = |idx: usize| (0..channels).any(|channel| empty(channel, idx));
        let flags = if let Some(mut flags) = self.image.take_flags() {
            flags.or_where(QualityFlags::NO_DATA, filled);
            Some(flags)
        } else {
            PixelFlags::from_fn(self.image.desc().size(), |idx| {
                if filled(idx) {
                    QualityFlags::NO_DATA
                } else {
                    QualityFlags::default()
                }
            })
        };
        self.image.set_flags(flags);
    }

    /// Reinterpret a combined mosaic stack as the calibration master it is.
    ///
    /// # Panics
    ///
    /// If the product has more than one channel, or is not a stack of mosaic frames. A CFA frame
    /// is a single mosaic plane; `CfaImage` has nowhere to put a second channel.
    pub(crate) fn into_cfa_master(self) -> CfaImage {
        assert_eq!(
            self.image.channel_count(),
            1,
            "a CFA master must be single-channel; got {} channels",
            self.image.channel_count()
        );
        let cfa_type = self
            .cfa_type
            .expect("a CFA master is stacked from mosaic frames");
        let mut image = self.image;
        let flags = image.take_flags();
        let metadata = std::mem::take(&mut image.metadata);
        let mut master = CfaImage::from_plane(image.into_pixels().into_mono(), cfa_type, metadata);
        master.set_flags(flags);
        master
    }
}

#[cfg(test)]
mod tests {
    use common::Buffer2;
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::image::linear_image::LinearImage;
    use crate::image::quality_map::QualityMap;
    use crate::stack_product::StackProduct;
    use crate::stack_product::coverage::Coverage;
    use crate::stack_product::run_report::RunReport;
    use crate::stack_product::weight_plane::{WeightKind, WeightPlane};
    use common::USize2;

    fn product(channels: usize, cfa_type: Option<CfaType>) -> StackProduct {
        let desc = PlanarDesc::new((2, 1), ChannelLayout::try_from(channels).unwrap());
        let mut image = LinearImage::from_interleaved(
            desc,
            (0..desc.sample_count()).map(|i| i as f32).collect(),
        );
        image.metadata.header.exposure_time = Some(30.0);
        image.metadata.derived.set_quantization_sigma(Some(0.25));
        StackProduct {
            image,
            coverage: None,
            weight: None,
            inverse_variance: None,
            dispersion: None,
            cfa_type,
            report: RunReport::default(),
        }
    }

    #[test]
    fn a_mosaic_stack_becomes_its_master() {
        let pattern = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
        let master = product(1, Some(pattern)).into_cfa_master();
        assert_eq!(master.data().pixels(), &[0.0, 1.0]);
        assert_eq!(master.cfa_type(), pattern);
        assert_eq!(master.metadata.header.exposure_time, Some(30.0));
        assert_eq!(master.metadata.derived.quantization_sigma(), Some(0.25));
        assert!(master.flags().is_none());
    }

    #[test]
    #[should_panic(expected = "a CFA master must be single-channel; got 3 channels")]
    fn a_color_stack_is_no_master() {
        product(3, Some(CfaType::Mono)).into_cfa_master();
    }

    #[test]
    #[should_panic(expected = "a CFA master is stacked from mosaic frames")]
    fn a_stack_of_demosaiced_frames_is_no_master() {
        product(1, None).into_cfa_master();
    }

    /// Of a 2×1 RGB product whose pixel 1 is empty in every channel and pixel 0 in channel 0
    /// alone, the image reads the fill value at each empty sample, the per-channel planes 0 or NaN
    /// there, the shared coverage only at pixel 1, and both pixels are flagged `NO_DATA`.
    #[test]
    fn filling_holds_each_plane_at_its_empty_value() {
        let measured =
            || QualityMap::PerChannel([0, 1, 2].map(|_| Buffer2::new((2, 1), vec![5.0; 2])));
        let mut filled = StackProduct {
            coverage: Some(Coverage::PerPixel(QualityMap::Shared(Buffer2::new(
                (2, 1),
                vec![1.0; 2],
            )))),
            weight: Some(WeightPlane {
                map: measured(),
                kind: WeightKind::Count,
            }),
            inverse_variance: Some(measured()),
            dispersion: Some(measured()),
            ..product(3, None)
        };
        filled.fill_where(|channel, idx| idx == 1 || channel == 0, -1.0);

        assert_eq!(filled.image.channel(0).pixels(), &[-1.0, -1.0]);
        assert_eq!(filled.image.channel(1).pixels(), &[1.0, -1.0]);
        let plane =
            |map: Option<&QualityMap>, channel| map.unwrap().channel(channel).pixels().to_vec();
        for channel in 0..3 {
            let kept = if channel == 0 { None } else { Some(5.0) };
            let expect = |empty: f32| [kept.unwrap_or(empty), empty];
            assert_eq!(
                plane(filled.weight.as_ref().map(|weight| &weight.map), channel),
                expect(0.0)
            );
            assert_eq!(
                plane(filled.inverse_variance.as_ref(), channel),
                expect(0.0)
            );
            let dispersion = plane(filled.dispersion.as_ref(), channel);
            assert_eq!(dispersion[0].is_nan(), channel == 0, "channel {channel}");
            assert!(dispersion[1].is_nan(), "channel {channel}");
        }
        let Some(Coverage::PerPixel(coverage)) = &filled.coverage else {
            unreachable!()
        };
        assert_eq!(coverage.channel(0).pixels(), &[1.0, 0.0]);
        let no_data = QualityFlags::NO_DATA.byte();
        assert_eq!(filled.image.flags().unwrap().bytes(), &[no_data, no_data]);

        let mut one_pixel = product(3, None);
        one_pixel.fill_where(|channel, idx| idx == 1 && channel == 2, -1.0);
        assert_eq!(one_pixel.image.flags().unwrap().bytes(), &[0, no_data]);

        // A full coverage stays full where no pixel is empty in every channel.
        let full = |empty: fn(usize, usize) -> bool| {
            let mut product = StackProduct {
                coverage: Some(Coverage::Full),
                ..product(3, None)
            };
            product.fill_where(empty, -1.0);
            product.coverage.unwrap()
        };
        assert!(matches!(full(|_, _| false), Coverage::Full));
        assert!(matches!(
            full(|channel, idx| idx == 1 && channel == 2),
            Coverage::Full
        ));
        let filled = full(|_, idx| idx == 1);
        assert_eq!(filled.per_pixel().unwrap().channel(0).pixels(), &[1.0, 0.0]);
    }

    #[test]
    fn a_coverage_becomes_its_image() {
        let size = USize2::new(3, 2);
        let image = Coverage::Full.into_image(size);
        assert_eq!(image.desc(), PlanarDesc::new((3, 2), ChannelLayout::Mono));
        assert_eq!(image.channel(0).pixels(), &[1.0; 6]);
        assert_eq!(Coverage::Full.to_plane(2, size).pixels(), &[1.0; 6]);
        let measured = Coverage::PerPixel(QualityMap::Shared(Buffer2::new(
            size,
            vec![0.0, 0.5, 1.0, 1.0, 0.5, 0.0],
        )));
        assert_eq!(
            measured.to_plane(1, size).pixels(),
            &[0.0, 0.5, 1.0, 1.0, 0.5, 0.0]
        );
        assert_eq!(
            measured.into_image(size).channel(0).pixels(),
            &[0.0, 0.5, 1.0, 1.0, 0.5, 0.0]
        );
    }
}
