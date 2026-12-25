//! Pixel distribution and accumulation for drizzle reconstruction.

mod band_scan;
mod drop_quad;
pub(crate) mod frame_source;
mod gaussian_taps;
mod input_map;
pub(crate) mod kernel_plan;
mod output_band;
pub(crate) mod output_sums;

use common::par;
use rayon::prelude::*;

use crate::drizzle::accumulator::band_scan::BandScan;
use crate::drizzle::accumulator::frame_source::{FrameSource, FrameTake};
use crate::drizzle::accumulator::kernel_plan::KernelPlan;
use crate::drizzle::accumulator::output_band::{CornerLattice, OutputBand, RadialScratch};
use crate::drizzle::accumulator::output_sums::OutputSums;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::frame::{Frame, Samples};
use crate::recycled::Recycled;
use crate::scratch_pool::ScratchPool;
use common::USize2;

/// Output bands per rayon worker, enough for work-stealing to even out bands that different
/// amounts of the input reach.
const BANDS_PER_WORKER: usize = 4;

/// The drizzle of a run's frames, built once from the run's geometry and kernel: its kernel
/// constants and the scratch every frame's scatter reuses.
#[derive(Debug)]
pub(crate) struct Drizzler {
    geometry: DrizzleGeometry,
    plan: KernelPlan,
    scans: Vec<BandScan>,
    bands: Recycled<OutputBand<'static>>,
    radial: ScratchPool<RadialScratch>,
    lattice: ScratchPool<CornerLattice>,
}

impl Drizzler {
    pub(crate) fn new(geometry: DrizzleGeometry, plan: KernelPlan) -> Self {
        Self {
            geometry,
            plan,
            scans: Vec::new(),
            bands: Recycled::default(),
            radial: ScratchPool::default(),
            lattice: ScratchPool::new(geometry.input.width()),
        }
    }

    /// Scatter the drops of `frame`, taken as `take` says, into `sums`, and count its input pixels
    /// whose position the warp's SIP correction could not invert.
    pub(crate) fn scatter(
        &mut self,
        frame: &DrizzleFrame<Frame<impl Samples>>,
        take: FrameTake<'_>,
        sums: &mut OutputSums,
    ) -> usize {
        let band_rows = Self::balanced_band_rows(self.geometry.output.height());
        self.scatter_in_bands(frame, take, sums, band_rows)
    }

    /// [`Self::scatter`] over output bands of `band_rows` rows each; the result does not depend
    /// on the band height, which the band-invariance test holds to.
    fn scatter_in_bands(
        &mut self,
        frame: &DrizzleFrame<Frame<impl Samples>>,
        take: FrameTake<'_>,
        sums: &mut OutputSums,
        band_rows: usize,
    ) -> usize {
        self.assert_admitted(frame);
        let USize2 { width, height } = self.geometry.output.size();
        if frame
            .source
            .flags()
            .is_some_and(|flags| flags.contains(QualityFlags::RESAMPLE_CARRIED))
        {
            sums.keep_flags();
        }
        let source = FrameSource::new(frame, take, self.geometry, sums.sums_variance());
        let plan = self.plan;
        let reach = plan.reach();
        self.scans.clear();
        self.scans
            .extend((0..height).step_by(band_rows).map(|start| {
                source.band_scan(&(start..(start + band_rows).min(height)), width, reach)
            }));

        let Self {
            ref scans,
            ref radial,
            ref lattice,
            bands: ref mut kept_bands,
            ..
        } = *self;
        let mut bands: Vec<OutputBand<'_>> = kept_bands.take();
        bands.extend(
            sums.spans(width * band_rows)
                .enumerate()
                .map(|(band, sums)| {
                    let start = band * band_rows;
                    OutputBand {
                        rows: start..(start + band_rows).min(height),
                        width,
                        sums,
                        idx: band,
                        scans,
                        radial,
                        lattice,
                    }
                }),
        );
        let unconverged = par::drain(&mut bands, ..)
            .map(|mut band| band.distribute(&source, plan))
            .sum::<usize>();
        kept_bands.put(bands);
        unconverged
    }

    /// What the run checked of every frame before it reached here.
    fn assert_admitted(&self, frame: &DrizzleFrame<Frame<impl Samples>>) {
        let DrizzleGeometry { input, deposit, .. } = self.geometry;
        debug_assert_eq!(frame.source.desc(), input, "a frame of another shape");
        // Two mosaics of other patterns reach the same channels, each photosite its color's.
        debug_assert_eq!(
            Deposit::of(&frame.source).output_layout(),
            deposit.output_layout(),
            "a frame of other channels"
        );
        debug_assert!(
            (0..input.channel_count()).all(|channel| frame
                .source
                .channel(channel)
                .iter()
                .all(|value| value.is_finite())),
            "a non-finite sample"
        );
        debug_assert!(
            frame
                .pixel_weight_map
                .as_ref()
                .is_none_or(|weights| weights.size() == input.size()),
            "pixel weights of another size"
        );
    }

    /// How many output rows one band covers: several per worker so rayon can steal, since a band's
    /// cost varies with how much of the input reaches it. Not tuned against the margin:
    /// over-scanning at a band boundary is nearly free (see `FrameSource::band_scan`).
    fn balanced_band_rows(output_height: usize) -> usize {
        let target = par::threads() * BANDS_PER_WORKER;
        output_height.div_ceil(target.max(1)).max(1)
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
pub(crate) mod test_internals {
    use common::Buffer2;

    use crate::combine::combined::FrameTerms;
    use crate::drizzle::accumulator::Drizzler;
    use crate::drizzle::accumulator::frame_source::FrameTake;
    use crate::drizzle::accumulator::kernel_plan::KernelPlan;
    use crate::drizzle::accumulator::output_sums::OutputSums;
    use crate::drizzle::deposit::Deposit;
    use crate::drizzle::drizzle_config::DrizzleConfig;
    use crate::drizzle::drizzle_frame::DrizzleFrame;
    use crate::drizzle::drizzle_geometry::DrizzleGeometry;
    use crate::drizzle::error::DrizzleError;
    use crate::drizzle::gated_product::GatedProduct;
    use crate::image::frame::{Frame, Samples};
    use crate::image::linear_image::LinearImage;
    use crate::registration::transform::Transform;
    use crate::registration::warp_transform::WarpTransform;
    use crate::stack_product::StackProduct;
    use crate::stack_product::quality_planes::QualityPlanes;
    use crate::stack_product::weight_plane::WeightKind;

    /// The drizzle with no stack before it: every frame at its own scale and a weight of 1, none
    /// of its pixels left out.
    #[derive(Debug)]
    pub(crate) struct DrizzleAccumulator {
        drizzler: Drizzler,
        sums: OutputSums,
        terms: FrameTerms,
        config: DrizzleConfig,
        frame_count: usize,
        unconverged_points: usize,
    }

    impl DrizzleAccumulator {
        /// An empty accumulator for frames shaped as `image`.
        pub(crate) fn new(
            image: &Frame<impl Samples>,
            config: DrizzleConfig,
        ) -> Result<Self, DrizzleError> {
            config.validate()?;
            let deposit = Deposit::of(image);
            let geometry =
                DrizzleGeometry::checked(image.desc(), image.size(), deposit, config.sampling)?;
            let planes = QualityPlanes {
                inverse_variance: false,
                ..QualityPlanes::STANDARD
            };
            Ok(Self {
                drizzler: Drizzler::new(geometry, KernelPlan::new(config.sampling)),
                sums: OutputSums::new(geometry.output.size(), deposit, planes),
                terms: FrameTerms::alike(geometry.output.channel_count()),
                config,
                frame_count: 0,
                unconverged_points: 0,
            })
        }

        fn add(&mut self, frame: &DrizzleFrame<Frame<impl Samples>>, band_rows: Option<usize>) {
            let take = FrameTake {
                terms: &self.terms,
                mask: None,
            };
            let height = self.drizzler.geometry.output.height();
            let rows = band_rows.unwrap_or_else(|| Drizzler::balanced_band_rows(height));
            self.unconverged_points +=
                self.drizzler
                    .scatter_in_bands(frame, take, &mut self.sums, rows);
            self.frame_count += 1;
        }

        pub(crate) fn add_frame(&mut self, frame: &DrizzleFrame<Frame<impl Samples>>) {
            self.add(frame, None);
        }

        /// Input pixels, over every frame added, whose position a warp's SIP correction could not
        /// invert.
        pub(crate) const fn unconverged_points(&self) -> usize {
            self.unconverged_points
        }

        /// Add `image` as an otherwise default frame. `transform` maps input pixels onto the
        /// reference, so the frame carries its inverse, the warp registration would report.
        pub(crate) fn add_image(
            &mut self,
            image: Frame<impl Samples>,
            transform: &Transform,
            pixel_weights: Option<&Buffer2<f32>>,
        ) {
            self.add_frame(&DrizzleFrame {
                source: image,
                warp: WarpTransform::from(transform.inverse()),
                pixel_weight_map: pixel_weights.cloned(),
            });
        }

        /// [`Self::add_frame`] with the output band height pinned.
        pub(crate) fn add_frame_with_band_rows(
            &mut self,
            frame: &DrizzleFrame<LinearImage>,
            band_rows: usize,
        ) {
            self.add(frame, Some(band_rows));
        }

        /// `Σw` per output pixel as deposited, in channel 0.
        pub(crate) fn accumulated_weights(&self) -> &Buffer2<f32> {
            self.sums.weight(0)
        }

        pub(crate) fn accumulated_flux_sum(&self, channel: usize) -> f64 {
            self.sums
                .data(channel)
                .pixels()
                .iter()
                .map(|&value| f64::from(value))
                .sum()
        }

        /// Every frame added: each pixel `Σw·x/Σw`, gated as the config says.
        pub(crate) fn finalize(self) -> StackProduct {
            GatedProduct {
                geometry: self.drizzler.geometry,
                config: &self.config,
                planes: QualityPlanes {
                    inverse_variance: false,
                    ..QualityPlanes::STANDARD
                },
                weight_kind: WeightKind::Count,
            }
            .of(self.sums.into_planes(self.frame_count))
        }
    }
}
