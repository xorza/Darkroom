//! The frame under distribution, in the shape the kernels read it.

use std::iter;
use std::ops::Range;

use arrayvec::ArrayVec;
use common::Buffer2;
use glam::{DVec2, USizeVec2};

use crate::combine::combined::FrameTerms;
use crate::drizzle::accumulator::band_scan::BandScan;
use crate::drizzle::accumulator::drop_quad::DropQuad;
use crate::drizzle::accumulator::input_map::{InputMap, OutputRect};
use crate::drizzle::accumulator::kernel_plan::DropReach;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::drizzle::outlier_mask::OutlierMask;
use crate::frame::frame_norm::PointNorm;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::frame::{Frame, Samples};
use crate::noise::ccd_noise::CcdNoise;
use common::USize2;

/// Area below which a square drop is discarded: the transform collapsed the input pixel to
/// nothing.
const JACOBIAN_MIN: f64 = 1e-30;

/// How the drizzle takes one frame: on the terms of the stack before it, without the pixels of
/// `mask`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameTake<'a> {
    pub(crate) terms: &'a FrameTerms,
    pub(crate) mask: Option<&'a OutlierMask>,
}

/// One input pixel's samples, one per channel, and the flags it carries to every output pixel its
/// drop reaches.
#[derive(Debug)]
pub(super) struct Fluxes {
    pub(super) values: ArrayVec<Flux, 3>,
    /// The output channel a mosaic photosite's one sample reaches alone, its color; `None` for a
    /// pixel whose every channel reaches its own.
    pub(super) color: Option<usize>,
    /// The pixel's [`QualityFlags::RESAMPLE_CARRIED`] flags, as a byte.
    pub(super) carried: u8,
}

/// One sample as it deposits: on the stack's scale, at the weight of its frame and its pixel.
#[derive(Debug, Clone, Copy)]
pub(super) struct Flux {
    pub(super) value: f32,
    pub(super) weight: f32,
    /// `weight` times the variance of `value`; 0 where the run sums no variance.
    pub(super) weighted_variance: f32,
}

/// One input pixel, as both the coordinate the transform takes and the flat index its samples live
/// at. The two travel together because the scan computes the index once per pixel, and deriving
/// one from the other again is the multiply the scan exists to hoist.
#[derive(Debug, Clone, Copy)]
pub(super) struct InputPixel {
    pub(super) pos: USizeVec2,
    pub(super) idx: usize,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum DropOutcome<T> {
    Landed(T),
    Empty,
    /// The pixel's position could not be inverted through the warp's SIP correction; the drizzle
    /// counts it.
    Unconverged,
}

/// A square drop's corners about its centre, in units of its half side, wound counterclockwise:
/// BL, BR, TR, TL.
pub(super) const QUAD_CORNERS: [DVec2; 4] = [
    DVec2::new(-1.0, -1.0),
    DVec2::new(1.0, -1.0),
    DVec2::new(1.0, 1.0),
    DVec2::new(-1.0, 1.0),
];

#[derive(Debug)]
pub(super) struct FrameSource<'a> {
    /// The channel planes, borrowed once for the frame, since `StackableImage::channel` is an enum
    /// match or a release assert that a per-deposit read would pay for every output pixel.
    planes: ArrayVec<&'a [f32], 3>,
    mosaic: Option<Mosaic>,
    /// One a channel, or one a color of a mosaic.
    slots: ArrayVec<SlotSource, 3>,
    flat_gain: Option<&'a FrameGain>,
    size: USize2,
    map: InputMap,
    pixel_weights: Option<&'a [f32]>,
    /// The frame's flags, when it carries any: [`QualityFlags::RESAMPLE_EXCLUDED`] keeps a pixel's
    /// drop out, [`QualityFlags::RESAMPLE_CARRIED`] travels with its drop.
    flags: Option<&'a PixelFlags>,
    mask: Option<&'a OutlierMask>,
}

/// How the samples of one slot deposit.
#[derive(Debug)]
struct SlotSource {
    norm: PointNorm,
    weight: f32,
    /// `None` where the run sums no variance.
    noise: Option<CcdNoise>,
}

impl<'a> FrameSource<'a> {
    /// `frame`'s image, taken as `take` says, under its warp (reference to input, as registration
    /// produces it) onto the grid of `geometry`; its samples' variances with them when
    /// `variances`.
    pub(super) fn new(
        frame: &'a DrizzleFrame<Frame<impl Samples>>,
        take: FrameTake<'a>,
        geometry: DrizzleGeometry,
        variances: bool,
    ) -> Self {
        let image = &frame.source;
        let desc = image.desc();
        let extent = geometry.grid.extent(geometry.registered);
        Self {
            planes: (0..desc.channel_count())
                .map(|channel| image.channel(channel).pixels())
                .collect(),
            mosaic: Deposit::of(image).mosaic(),
            slots: take
                .terms
                .slots
                .iter()
                .map(|slot| SlotSource {
                    norm: slot.norm.over(extent),
                    weight: slot.weight,
                    noise: variances.then_some(slot.noise),
                })
                .collect(),
            flat_gain: image.flat_gain(),
            size: desc.size(),
            map: InputMap::new(&frame.warp, geometry.grid.reference_map()),
            pixel_weights: frame.pixel_weight_map.as_ref().map(Buffer2::pixels),
            flags: image.flags(),
            mask: take.mask,
        }
    }

    pub(super) const fn width(&self) -> usize {
        self.size.width
    }

    /// What `pixel` deposits, its drop centred at `centre` of the output.
    #[inline]
    pub(super) fn fluxes(&self, pixel: InputPixel, centre: DVec2) -> Fluxes {
        let color = self.mosaic.map(|mosaic| mosaic.slot_at(pixel.pos));
        let pixel_weight = self.pixel_weights.map_or(1.0, |weights| weights[pixel.idx]);
        let flux = |plane: &[f32], slot: usize| {
            let SlotSource {
                norm,
                weight,
                noise,
            } = &self.slots[slot];
            let sample = plane[pixel.idx];
            let weight = weight * pixel_weight;
            Flux {
                value: norm.apply(sample, centre),
                weight,
                weighted_variance: noise.map_or(0.0, |noise| {
                    let flat = self.flat_gain.map_or(1.0, |gain| {
                        gain.at(slot, pixel.pos.x as f32, pixel.pos.y as f32)
                    });
                    noise.at(flat).variance(sample) * norm.gain * norm.gain * weight
                }),
            }
        };
        Fluxes {
            values: if let Some(color) = color {
                iter::once(flux(self.planes[0], color)).collect()
            } else {
                let planes = self.planes.iter().enumerate();
                planes
                    .map(|(channel, plane)| flux(plane, channel))
                    .collect()
            },
            color,
            carried: self.flags.map_or(0, |flags| {
                flags.at(pixel.idx).byte() & QualityFlags::RESAMPLE_CARRIED.byte()
            }),
        }
    }

    /// Where the drop at `pixel` is centred on the output grid, the one thing a fixed-footprint
    /// kernel reads of the map. No Jacobian is computed, as STScI's point, turbo, Gaussian and
    /// Lanczos kernels compute none: a footprint does not follow the magnification, so a magnified
    /// frame's drops already give each output pixel less.
    #[inline]
    pub(super) fn centre(&self, pixel: InputPixel) -> DropOutcome<DVec2> {
        if !self.deposits(pixel) {
            return DropOutcome::Empty;
        }
        let pos = DVec2::new(pixel.pos.x as f64, pixel.pos.y as f64);
        match self.map.pos(pos) {
            Some(centre) => DropOutcome::Landed(centre),
            None => DropOutcome::Unconverged,
        }
    }

    /// Whether a position costs a Newton inversion, that of a warp with SIP.
    pub(super) const fn inverts(&self) -> bool {
        matches!(self.map, InputMap::Sip(_))
    }

    /// Where input point `p` lands on the output grid, or `None` when the SIP inverse does not
    /// converge there.
    #[inline]
    pub(super) fn pos(&self, p: DVec2) -> Option<DVec2> {
        self.map.pos(p)
    }

    /// The drop at `pixel` as the quadrilateral its corners map to, shrunk to `half_drop` either
    /// side of its centre.
    #[inline]
    pub(super) fn quad(&self, pixel: InputPixel, half_drop: f64) -> DropOutcome<DropQuad> {
        let centre = pixel.pos.as_dvec2();
        self.quad_of(pixel, || {
            let mut corners = QUAD_CORNERS;
            for corner in &mut corners {
                *corner = self.map.pos(centre + *corner * half_drop)?;
            }
            Some(corners)
        })
    }

    /// The drop at `pixel` as the quadrilateral of `corners`, in the order of [`QUAD_CORNERS`],
    /// asked for only when the pixel deposits and `None` when one does not invert.
    #[inline]
    pub(super) fn quad_of(
        &self,
        pixel: InputPixel,
        corners: impl FnOnce() -> Option<[DVec2; 4]>,
    ) -> DropOutcome<DropQuad> {
        if !self.deposits(pixel) {
            return DropOutcome::Empty;
        }
        let Some(corners) = corners() else {
            return DropOutcome::Unconverged;
        };

        // The magnification is the quadrilateral's own signed area, from the cross product of its
        // diagonals: measured, so it holds for any transform.
        let area = 0.5 * (corners[1] - corners[3]).perp_dot(corners[0] - corners[2]);
        if area.abs() < JACOBIAN_MIN {
            return DropOutcome::Empty;
        }
        DropOutcome::Landed(DropQuad {
            corners,
            density: 1.0 / area.abs(),
        })
    }

    /// The input pixels whose drops can reach output `rows` of a grid `output_width` wide: a drop
    /// reaches `reach.output` output rows, or `reach.input` input rows, from its pixel's centre.
    ///
    /// The output rows and columns widened by `reach.output` (a rotated drop also reaches the band
    /// from beside the grid) are taken back to the input, and the pixels within `reach.input` of
    /// that are scanned. Exact rather than estimated, and generous by a row and a column, since
    /// over-scanning costs one transform and a rejected test per pixel while under-scanning would
    /// drop flux.
    ///
    /// A closed-form map also limits each row to the columns its outline spans there, so a band of
    /// a rotated frame reads the slanted strip of the input that reaches it. A SIP map scans whole
    /// rows: its outline is sampled, and a fold it does not see would lose drops at its columns.
    /// Every pixel of a row is then tried, so the pixels its inverse cannot place are counted the
    /// same whatever the bands.
    pub(super) fn band_scan(
        &self,
        rows: &Range<usize>,
        output_width: usize,
        reach: DropReach,
    ) -> BandScan {
        let band = OutputRect {
            min: DVec2::new(-reach.output, rows.start as f64 - reach.output),
            max: DVec2::new(
                output_width as f64 - 1.0 + reach.output,
                rows.end as f64 - 1.0 + reach.output,
            ),
        };
        BandScan::new(self.map.outline(band, reach.input), self.size)
    }

    /// Whether `pixel` deposits: not when its weight is zero, its flags exclude it or the mask
    /// rejects it.
    ///
    /// Letting a zero weight through would count the frame as covering every pixel it reached. An
    /// excluded pixel's decoder fill under a null would otherwise pull every output pixel it
    /// reaches toward the frame's median.
    #[inline]
    fn deposits(&self, pixel: InputPixel) -> bool {
        let excluded = self.flags.is_some_and(|flags| {
            flags
                .at(pixel.idx)
                .intersects(QualityFlags::RESAMPLE_EXCLUDED)
        });
        !excluded
            && self
                .pixel_weights
                .is_none_or(|weights| weights[pixel.idx] > 0.0)
            && self.mask.is_none_or(|mask| !mask.rejects(pixel.pos))
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use std::ops::Range;

    use crate::combine::combined::FrameTerms;
    use crate::drizzle::accumulator::frame_source::{FrameSource, FrameTake};
    use crate::drizzle::accumulator::kernel_plan::DropReach;
    use crate::drizzle::deposit::Deposit;
    use crate::drizzle::drizzle_frame::DrizzleFrame;
    use crate::drizzle::drizzle_geometry::DrizzleGeometry;
    use crate::drizzle::drizzle_sampling::{DrizzleSampling, DrizzleScale};
    use crate::image::linear_image::LinearImage;

    /// The input rows the band of output rows 0 to 3, on a grid `output_width` wide at `frame`'s
    /// own scale, would scan for drops that `reach` so far, each with its columns.
    pub(crate) fn band_scan(
        frame: &DrizzleFrame<LinearImage>,
        output_width: usize,
        reach: DropReach,
    ) -> impl Iterator<Item = (usize, Range<usize>)> {
        let desc = frame.source.desc();
        let sampling = DrizzleSampling::Point {
            scale: DrizzleScale::new(1.0),
        };
        let geometry =
            DrizzleGeometry::checked(desc, desc.size(), Deposit::of(&frame.source), sampling)
                .unwrap();
        let take = FrameTake {
            terms: &FrameTerms::alike(desc.channel_count()),
            mask: None,
        };
        let scan =
            FrameSource::new(frame, take, geometry, false).band_scan(&(0..4), output_width, reach);
        scan.rows().map(move |row| (row, scan.cols(row)))
    }
}
