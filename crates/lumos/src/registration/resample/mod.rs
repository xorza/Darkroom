//! Image resampling orchestration for registered frames.

use std::ops::Range;

use arrayvec::ArrayVec;
use common::{Buffer2, par};
use imaginarium::{PlanarDesc, PlanarImage};
use rayon::iter::Either;
use rayon::prelude::*;

use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::frame_buffers::{FrameBuffers, NewFrame};
use crate::image::flags::flag_counts::FlagCounts;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::registration::resample::cut_window::WindowScratch;
use crate::registration::resample::flagged_sources::FlagScratch;
use crate::registration::resample::frame_sampler::{FrameSampler, RowOutput, SampleMethod};
use crate::registration::resample::row_poss::RowPoss;
use crate::registration::resample::warp_config::WarpConfig;
use crate::registration::warp_transform::WarpTransform;
use crate::registration::warp_transform::footprint::Footprint;
use crate::scratch_pool::{ScratchPool, Shapeless};
use common::USize2;

pub(crate) mod blot;
mod cut_window;
mod filled_window;
mod flagged_sources;
mod frame_sampler;
mod interior_window;
mod ringing_floor;
pub(super) mod row_poss;
mod source_pos;
mod tap_window;
pub(crate) mod warp_config;
mod warp_kernel;

/// Output of [`WarpConfig::warp`](crate::WarpConfig::warp): the aligned image plus per-pixel
/// support and confidence maps.
///
/// `coverage[p] ∈ [0, 1]` is the share of the interpolation kernel's magnitude that lands on
/// measured source pixels: off the source, and on a pixel flagged a null, a cosmic ray, a defect or
/// its repair, no sample is taken, and what the sample has there is interpolated from the pixels
/// around. It is an inclusion mask, not a statistical weight. A bound at
/// saturation or the flat's floor is sampled like any value, and the image's flags carry it to
/// every output pixel whose sample gave it weight.
///
/// `confidence[p]` is the inverse white-noise variance factor implied by the normalized
/// interpolation coefficients: an interpolated sample's white noise is `σ²/confidence`. The
/// combine divides each sample's noise model by it and does not weight the mean by it, as Siril,
/// PixInsight and DSS do not: the noise it leaves is correlated between neighbours, and weighting
/// by it would discount the unwarped reference (confidence 1) by about 0.79 against a Lanczos3
/// frame and 0.41 against a bilinear one, and beat with the sub-pixel phase across a rotated
/// field. The price: the weights no longer make each weighted variance equal, `wᵢvᵢ = 1`, at a
/// warped pixel.
///
/// A warp writes every field in full, so a result can take the next frame without clearing.
/// Reusing one set per worker avoids a fresh plane's first-touch page faults: measured ~22% of a
/// 16 MP warp, ~0.1 ms per MiB of plane.
#[derive(Debug)]
pub struct WarpResult {
    /// The aligned image. Its flags are the carried flags of the source pixels each output
    /// pixel's sample gave weight.
    pub image: LinearImage,
    pub coverage: Buffer2<f32>,
    pub confidence: Buffer2<f32>,
}

/// What a warp works in beside its result: each worker's row scratch and each frame's flag planes.
#[derive(Debug, Default)]
pub(crate) struct WarpScratch {
    rows: ScratchPool<RowScratch>,
    frames: ScratchPool<FrameScratch>,
}

/// The flag planes of one frame's warp: its source's, and the warped ones.
#[derive(Debug, Default)]
struct FrameScratch {
    sources: FlagScratch,
    /// A plane for the warped flags, kept from a frame that carried none.
    output: Option<Buffer2<u8>>,
}

impl Shapeless for FrameScratch {}

/// The sizes of the frame a warp reads and of the one it makes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WarpSizes {
    pub(crate) source: USize2,
    pub(crate) output: USize2,
}

/// The sizes of a warp, and the columns and rows of its output its source can reach.
///
/// A SIP polynomial turns back far from the stars it was fitted to, so an output pixel there would
/// sample the source a second time: past the source's own footprint nothing is sampled.
#[derive(Debug, Clone)]
pub(crate) struct WarpExtent {
    sizes: WarpSizes,
    columns: Range<usize>,
    rows: Range<usize>,
}

impl WarpExtent {
    /// All of the output, for a map without a turn.
    pub(crate) const fn whole(sizes: WarpSizes) -> Self {
        Self {
            sizes,
            columns: 0..sizes.output.width,
            rows: 0..sizes.output.height,
        }
    }

    pub(crate) fn of(warp: &WarpTransform, sizes: WarpSizes) -> Self {
        let whole = Self::whole(sizes);
        if warp.sip().is_none() {
            return whole;
        }
        let Some([low, high]) = Footprint::of(warp, sizes.source).bounds() else {
            return whole;
        };
        // A pixel beyond the box, for what an edge bends between two points of the footprint.
        #[expect(
            clippy::cast_sign_loss,
            reason = "each end is clamped to the output, from 0 up"
        )]
        let span = |low: f64, high: f64, len: usize| {
            let end = len as f64;
            let first = (low.ceil() - 1.0).clamp(0.0, end) as usize;
            first..((high.floor() + 2.0).clamp(0.0, end) as usize).max(first)
        };
        Self {
            columns: span(low.x, high.x, sizes.output.width),
            rows: span(low.y, high.y, sizes.output.height),
            sizes,
        }
    }
}

impl WarpScratch {
    /// The most bytes one warp of `sizes` on `workers` holds here: what its source's flags are
    /// prepared in, and the plane for the warped ones. A row's scratch is not counted.
    pub(crate) const fn heap_bytes(sizes: WarpSizes, workers: usize) -> usize {
        FlagScratch::heap_bytes(sizes.source, workers) + sizes.output.pixel_count()
    }
}

impl FrameScratch {
    fn keep(&mut self, flags: Option<PixelFlags>) {
        if let Some(flags) = flags {
            self.output = Some(flags.into_buffer());
        }
    }

    /// A plane for the warped flags of a frame of `size`: the one kept here, or a new one. Every
    /// pixel is written, so none is cleared.
    fn output(&mut self, size: USize2) -> Buffer2<u8> {
        match self.output.take() {
            Some(plane) if plane.size() == size => plane,
            _ => Buffer2::new_default(size),
        }
    }

    /// The warped flags in `plane`; the plane kept here when it holds none.
    fn finish(&mut self, plane: Buffer2<u8>) -> Option<PixelFlags> {
        let counts = FlagCounts::of(plane.pixels());
        if counts.any() {
            PixelFlags::from_counted(plane, counts)
        } else {
            self.output = Some(plane);
            None
        }
    }
}

/// What one row of a warp works in: the row's source positions and its pixel's window.
#[derive(Debug, Default)]
pub(crate) struct RowScratch {
    poss: RowPoss,
    window: WindowScratch,
}

impl Shapeless for RowScratch {}

#[derive(Debug)]
struct QualityRow<'a> {
    coverage: &'a mut [f32],
    confidence: &'a mut [f32],
    flags: Option<&'a mut [u8]>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Warp<'a> {
    pub(crate) transform: &'a WarpTransform,
    pub(crate) params: WarpConfig,
}

impl WarpResult {
    /// A result of `desc`, for warps onto an output of that size.
    pub(crate) fn new(desc: PlanarDesc) -> Self {
        Self {
            image: LinearImage::new(
                PlanarImage::new_zeroed(desc),
                None,
                ImageMetadata::default(),
            ),
            coverage: Buffer2::new_default(desc.size()),
            confidence: Buffer2::new_default(desc.size()),
        }
    }

    /// Warp `image` by `warp` into this result, whose size the output has, overwriting all three
    /// planes and replacing the flags and the metadata, in `scratch`.
    ///
    /// Each row's source positions are evaluated once (a SIP correction is the expensive part of a
    /// non-linear warp) and every channel, the quality maps and the flags sample at them.
    pub(crate) fn warp_into(&mut self, image: &LinearImage, warp: Warp<'_>, scratch: &WarpScratch) {
        let Warp {
            transform: warp_transform,
            params: config,
        } = warp;
        let output = self.image.desc();
        assert_eq!(
            output.layout(),
            image.desc().layout(),
            "warp buffers were made for a frame of other channels"
        );
        let size = output.size();
        let width = size.width;
        let sizes = WarpSizes {
            source: image.size(),
            output: size,
        };
        let extent = WarpExtent::of(warp_transform, sizes);
        let method = SampleMethod::for_frame(config, warp_transform, &extent);
        let Self {
            image: warped,
            coverage,
            confidence,
        } = self;
        let mut frame_scratch = scratch.frames.acquire();
        // The last frame's flag plane is this frame's, so a worker never holds two.
        frame_scratch.keep(warped.take_flags());
        let mut flag_plane = image
            .flags()
            .filter(|flags| flags.contains(QualityFlags::RESAMPLE_CARRIED))
            .map(|_| frame_scratch.output(size));
        // The sampler borrows the flag scratch, so it ends before the plane is kept.
        {
            let flagged = image
                .flags()
                .map(|flags| frame_scratch.sources.prepare(flags, method.window_reach()));
            let sampler = FrameSampler::new(method, image, flagged.as_ref());
            let warp_row = |scratch: &mut RowScratch,
                            y: usize,
                            channel_rows: &mut [&mut [f32]],
                            QualityRow {
                                coverage: coverage_row,
                                confidence: confidence_row,
                                flags,
                            }: QualityRow<'_>| {
                scratch.poss.fill(y, warp_transform, &extent);
                let poss = scratch.poss.poss();
                sampler.sample_row(
                    poss,
                    &mut scratch.window,
                    RowOutput {
                        channels: channel_rows,
                        coverage: coverage_row,
                        confidence: confidence_row,
                        flags,
                    },
                );
            };

            // A plane of flags is a row's like the others; with none, each row writes none.
            let flag_rows = match flag_plane.as_mut() {
                Some(plane) => Either::Left(par::chunks_mut(plane.pixels_mut(), width).map(Some)),
                None => Either::Right(par::into_iter(0..size.height).map(|_| None)),
            };
            let quality_rows = par::chunks_mut(coverage.pixels_mut(), width)
                .zip(par::chunks_mut(confidence.pixels_mut(), width))
                .zip(flag_rows)
                .map(|((coverage, confidence), flags)| QualityRow {
                    coverage,
                    confidence,
                    flags,
                });
            let mut planes: ArrayVec<&mut Buffer2<f32>, 3> =
                warped.planes_mut(Edit::KeepsScale).collect();
            match planes.as_mut_slice() {
                [mono] => par::chunks_mut(mono.pixels_mut(), width)
                    .zip(quality_rows)
                    .enumerate()
                    .for_each(|(y, (channel, quality))| {
                        let scratch = &mut scratch.rows.acquire();
                        warp_row(scratch, y, &mut [channel], quality);
                    }),
                [red, green, blue] => par::chunks_mut(red.pixels_mut(), width)
                    .zip(par::chunks_mut(green.pixels_mut(), width))
                    .zip(par::chunks_mut(blue.pixels_mut(), width))
                    .zip(quality_rows)
                    .enumerate()
                    .for_each(|(y, (((red, green), blue), quality))| {
                        let scratch = &mut scratch.rows.acquire();
                        warp_row(scratch, y, &mut [red, green, blue], quality);
                    }),
                _ => unreachable!("an image has one channel or three"),
            }
            drop(planes);
            // Set once the planes are written, as writing them drops the noise facts of the
            // samples that were there. An interpolated sample mixes source samples, so one
            // sample's quantization step no longer bounds its noise; the nearest pixel is still
            // one. The mosaic's noise, measured before any warp, stays.
            warped.metadata = image.metadata.clone();
            if method.interpolates() {
                warped.metadata.derived.after_resample();
            }
            warped.set_flat_gain(image.flat_gain().map(|gain| {
                FrameGain::Own(Box::new(gain.warped(|p| warp_transform.apply(p), size)))
            }));
        }
        warped.set_flags(flag_plane.and_then(|plane| frame_scratch.finish(plane)));
    }
}

/// A warped frame on its way to its tier: the resident tier keeps the set as the frame, the
/// spilled one hands it back for the next warp.
impl FrameBuffers for WarpResult {
    type Samples = PlanarImage;

    fn image(&self) -> &LinearImage {
        &self.image
    }

    fn quality(&self) -> FrameQuality<&Buffer2<f32>> {
        FrameQuality::Planes {
            coverage: &self.coverage,
            confidence: &self.confidence,
        }
    }

    fn into_new(self) -> NewFrame<LinearImage> {
        let Self {
            image,
            coverage,
            confidence,
        } = self;
        NewFrame {
            image,
            quality: FrameQuality::Planes {
                coverage,
                confidence,
            },
        }
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
