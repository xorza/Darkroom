//! [`OutputSums`]: every drop of a run's frames, summed on the output grid.

use std::iter;
use std::slice::ChunksMut;

use arrayvec::ArrayVec;
use common::{Buffer2, USize2, par};
use rayon::prelude::*;

use crate::drizzle::accumulator::frame_source::{Flux, Fluxes};
use crate::drizzle::deposit::Deposit;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::stack_product::quality_planes::QualityPlanes;

const SCATTER_PLANES: usize = 4;
/// The least freedom, a share of the drops' area, that is not the rounding of a sum of drops from
/// one sample: far above the few 1e-7 the sums' `f32` leaves.
const FREEDOM_FLOOR: f64 = 1e-5;

/// The drops of every frame on the output grid. A drop of input value `y`, normalized, sharing
/// area `a` with an output pixel, deposits `w·y` at a weight `w = a·(frame weight)·(pixel weight)`.
#[derive(Debug)]
pub(crate) struct OutputSums {
    channels: ArrayVec<ChannelSums, 3>,
    /// The count of the frames that reached each pixel, negative while the frame being scattered
    /// reached it too: one plane every channel shares, or one a color of a mosaic. None unless
    /// asked for.
    coverage: ArrayVec<Buffer2<f32>, 3>,
    /// The flags the drops carried; allocated when a frame carrying any arrives.
    flags: Option<Buffer2<u8>>,
}

#[derive(Debug)]
struct ChannelSums {
    /// `Σw·y`.
    data: Buffer2<f32>,
    /// `Σw`.
    weight: Buffer2<f32>,
    /// `Σw²·v`, `v` the variance of `y`.
    variance: Option<Buffer2<f32>>,
    scatter: Option<ScatterSums>,
}

/// What the scatter of a pixel's samples is read from. Drops of one source variance `σ²`, each
/// sample's `v = σ²/(frame weight·pixel weight)`, scatter about their mean by
/// `E Σw(y − ȳ)² = σ²·(Σa − Σwa/Σw)`, and the mean's variance is `σ²·Σwa/(Σw)²`.
#[derive(Debug)]
struct ScatterSums {
    /// The first sample to reach the pixel, NaN before one does: the others are squared from it,
    /// so a level far above its noise loses none of it to rounding.
    origin: Buffer2<f32>,
    /// `Σw·(y − origin)²`.
    squares: Buffer2<f32>,
    /// `Σa`.
    shares: Buffer2<f32>,
    /// `Σw·a`.
    weighted_shares: Buffer2<f32>,
}

/// The sums as planes: each channel's mean, and what was asked for beside it.
#[derive(Debug)]
pub(crate) struct DrizzledPlanes {
    /// `Σw·y/Σw`, 0 where no weight landed.
    pub(crate) pixels: ArrayVec<Buffer2<f32>, 3>,
    pub(crate) weight: ArrayVec<Buffer2<f32>, 3>,
    pub(crate) inverse_variance: Option<ArrayVec<Buffer2<f32>, 3>>,
    pub(crate) dispersion: Option<ArrayVec<Buffer2<f32>, 3>>,
    /// The share of the frames that reached each pixel, a plane as the sums kept them.
    pub(crate) coverage: Option<ArrayVec<Buffer2<f32>, 3>>,
    pub(crate) flags: Option<PixelFlags>,
}

/// Every sum restricted to one contiguous span of the grid: a band of rows.
#[derive(Debug)]
pub(super) struct SumsSpan<'a> {
    channels: ArrayVec<ChannelSpan<'a>, 3>,
    coverage: ArrayVec<&'a mut [f32], 3>,
    flags: Option<&'a mut [u8]>,
}

#[derive(Debug)]
struct ChannelSpan<'a> {
    data: &'a mut [f32],
    weight: &'a mut [f32],
    variance: Option<&'a mut [f32]>,
    scatter: Option<ScatterSpan<'a>>,
}

#[derive(Debug)]
struct ScatterSpan<'a> {
    origin: &'a mut [f32],
    squares: &'a mut [f32],
    shares: &'a mut [f32],
    weighted_shares: &'a mut [f32],
}

impl OutputSums {
    /// Empty sums of `deposit`'s frames over an output of `size`, with what `planes` need.
    pub(crate) fn new(size: USize2, deposit: Deposit, planes: QualityPlanes) -> Self {
        let plane = || Buffer2::new_default(size);
        Self {
            channels: (0..deposit.output_layout().count())
                .map(|_| ChannelSums {
                    data: plane(),
                    weight: plane(),
                    variance: planes.inverse_variance.then(plane),
                    scatter: planes.dispersion.then(|| ScatterSums {
                        origin: Buffer2::new_filled(size, f32::NAN),
                        squares: plane(),
                        shares: plane(),
                        weighted_shares: plane(),
                    }),
                })
                .collect(),
            coverage: (0..if planes.coverage {
                deposit.coverage_planes()
            } else {
                0
            })
                .map(|_| Buffer2::new_default(size))
                .collect(),
            flags: None,
        }
    }

    /// The bytes the sums of [`Self::new`] hold a pixel, their flags among them.
    pub(crate) const fn pixel_bytes(deposit: Deposit, planes: QualityPlanes) -> usize {
        let channel =
            2 + planes.inverse_variance as usize + SCATTER_PLANES * planes.dispersion as usize;
        let coverage = deposit.coverage_planes() * planes.coverage as usize;
        (deposit.output_layout().count() * channel + coverage) * size_of::<f32>() + size_of::<u8>()
    }

    /// Whether a sample's variance is summed, and so read.
    pub(super) fn sums_variance(&self) -> bool {
        self.channels.iter().any(|sums| sums.variance.is_some())
    }

    /// Make room for flags a frame is about to deposit.
    pub(super) fn keep_flags(&mut self) {
        let size = self.channels[0].data.size();
        self.flags.get_or_insert_with(|| Buffer2::new_default(size));
    }

    /// The sums in spans of `len` pixels, in order.
    pub(super) fn spans(&mut self, len: usize) -> impl Iterator<Item = SumsSpan<'_>> {
        let mut channels: ArrayVec<ChannelChunks<'_>, 3> = self
            .channels
            .iter_mut()
            .map(|sums| ChannelChunks::new(sums, len))
            .collect();
        let mut coverage: ArrayVec<ChunksMut<'_, f32>, 3> = self
            .coverage
            .iter_mut()
            .map(|plane| plane.pixels_mut().chunks_mut(len))
            .collect();
        let mut flags = self
            .flags
            .as_mut()
            .map(|plane| plane.pixels_mut().chunks_mut(len));
        iter::from_fn(move || {
            Some(SumsSpan {
                channels: channels
                    .iter_mut()
                    .map(ChannelChunks::next)
                    .collect::<Option<_>>()?,
                coverage: coverage.iter_mut().map(next_chunk).collect(),
                flags: flags.as_mut().map(next_chunk),
            })
        })
    }

    /// The planes of `frame_count` frames' sums, each made in the memory of a sum it is read from
    /// where one is free.
    pub(crate) fn into_planes(self, frame_count: usize) -> DrizzledPlanes {
        let Self {
            channels,
            coverage,
            flags,
        } = self;
        let mut planes = DrizzledPlanes {
            pixels: ArrayVec::new(),
            weight: ArrayVec::new(),
            inverse_variance: channels[0].variance.is_some().then(ArrayVec::new),
            dispersion: channels[0].scatter.is_some().then(ArrayVec::new),
            coverage: None,
            flags: flags.and_then(PixelFlags::from_bytes),
        };
        for sums in channels {
            let ChannelSums {
                mut data,
                weight,
                variance,
                scatter,
            } = sums;
            if let (Some(dispersion), Some(scatter)) = (&mut planes.dispersion, scatter) {
                dispersion.push(scatter.into_dispersion(&data, &weight));
            }
            if let (Some(inverse), Some(mut variance)) = (&mut planes.inverse_variance, variance) {
                par::iter_mut(variance.pixels_mut())
                    .zip(par::iter(weight.pixels()))
                    .for_each(|(value, &weight)| {
                        *value = if weight > 0.0 {
                            let weight = f64::from(weight);
                            (weight * weight / f64::from(*value)) as f32
                        } else {
                            0.0
                        };
                    });
                inverse.push(variance);
            }
            par::iter_mut(data.pixels_mut())
                .zip(par::iter(weight.pixels()))
                .for_each(|(value, &weight)| {
                    *value = if weight > 0.0 { *value / weight } else { 0.0 };
                });
            planes.pixels.push(data);
            planes.weight.push(weight);
        }
        if !coverage.is_empty() {
            let frames = frame_count as f32;
            planes.coverage = Some(
                coverage
                    .into_iter()
                    .map(|mut counts| {
                        par::iter_mut(counts.pixels_mut()).for_each(|count| *count /= frames);
                        counts
                    })
                    .collect(),
            );
        }
        planes
    }
}

impl ScatterSums {
    /// The variance of each mean `data/weight` as its samples scatter, in the memory of the
    /// squares; NaN where they are too few to scatter.
    fn into_dispersion(self, data: &Buffer2<f32>, weight: &Buffer2<f32>) -> Buffer2<f32> {
        let Self {
            origin,
            mut squares,
            shares,
            weighted_shares,
        } = self;
        par::iter_mut(squares.pixels_mut())
            .zip(par::iter(data.pixels()))
            .zip(par::iter(weight.pixels()))
            .zip(par::iter(origin.pixels()))
            .zip(par::iter(shares.pixels()))
            .zip(par::iter(weighted_shares.pixels()))
            .for_each(
                |(((((squares, &data), &weight), &origin), &shares), &weighted)| {
                    let weight = f64::from(weight);
                    let weighted = f64::from(weighted);
                    let offset = f64::from(data) / weight - f64::from(origin);
                    let scatter = f64::from(*squares) - weight * offset * offset;
                    let freedom = f64::from(shares) - weighted / weight;
                    // One drop's freedom is 0, and rounding can leave it a few ulps of its share.
                    let some = weight > 0.0 && freedom > FREEDOM_FLOOR * f64::from(shares);
                    *squares = if some {
                        (scatter.max(0.0) / freedom * weighted / (weight * weight)) as f32
                    } else {
                        f32::NAN
                    };
                },
            );
        squares
    }
}

/// One channel's planes, each cut in spans.
#[derive(Debug)]
struct ChannelChunks<'a> {
    data: ChunksMut<'a, f32>,
    weight: ChunksMut<'a, f32>,
    variance: Option<ChunksMut<'a, f32>>,
    scatter: Option<[ChunksMut<'a, f32>; SCATTER_PLANES]>,
}

impl<'a> ChannelChunks<'a> {
    fn new(sums: &'a mut ChannelSums, len: usize) -> Self {
        let ChannelSums {
            data,
            weight,
            variance,
            scatter,
        } = sums;
        let chunks = |plane: &'a mut Buffer2<f32>| plane.pixels_mut().chunks_mut(len);
        Self {
            data: chunks(data),
            weight: chunks(weight),
            variance: variance.as_mut().map(chunks),
            scatter: scatter.as_mut().map(|sums| {
                [
                    chunks(&mut sums.origin),
                    chunks(&mut sums.squares),
                    chunks(&mut sums.shares),
                    chunks(&mut sums.weighted_shares),
                ]
            }),
        }
    }

    /// The next span, `None` past the last.
    fn next(&mut self) -> Option<ChannelSpan<'a>> {
        Some(ChannelSpan {
            data: self.data.next()?,
            weight: next_chunk(&mut self.weight),
            variance: self.variance.as_mut().map(next_chunk),
            scatter: self.scatter.as_mut().map(|chunks| {
                let [origin, squares, shares, weighted_shares] = chunks.each_mut().map(next_chunk);
                ScatterSpan {
                    origin,
                    squares,
                    shares,
                    weighted_shares,
                }
            }),
        })
    }
}

fn next_chunk<'a, T>(chunks: &mut ChunksMut<'a, T>) -> &'a mut [T] {
    chunks.next().expect("every plane has a chunk per span")
}

impl SumsSpan<'_> {
    /// Deposit one input pixel's `fluxes`, sharing `share` of its area with the pixel at `idx`.
    ///
    /// The flux values travel rather than the coordinate they came from, so there is no
    /// input/output pair to mix up, and the samples are read once per drop, not per output pixel.
    /// Which planes there are is fixed for a run, so each test of one is a branch that always goes
    /// one way.
    #[inline]
    pub(super) fn add(&mut self, fluxes: &Fluxes, idx: usize, share: f32) {
        // A tap of zero weight, where a Lanczos lobe crosses zero, deposits and carries nothing.
        if share == 0.0 {
            return;
        }
        let covered = match fluxes.color {
            None => {
                for (channel, flux) in self.channels.iter_mut().zip(&fluxes.values) {
                    channel.add(flux, idx, share);
                }
                0
            }
            Some(color) => {
                self.channels[color].add(&fluxes.values[0], idx, share);
                color
            }
        };
        if let Some(coverage) = self.coverage.get_mut(covered) {
            coverage[idx] = -coverage[idx].abs();
        }
        if let Some(flags) = &mut self.flags {
            flags[idx] |= fluxes.carried;
        }
    }

    /// Count the frame whose drops were deposited last, once at each pixel it reached.
    pub(super) fn count_frame(&mut self) {
        for coverage in &mut self.coverage {
            for count in coverage.iter_mut() {
                *count = count.abs() + f32::from(count.is_sign_negative());
            }
        }
    }
}

impl ChannelSpan<'_> {
    #[inline(always)]
    fn add(&mut self, flux: &Flux, idx: usize, share: f32) {
        let weight = flux.weight * share;
        self.data[idx] += flux.value * weight;
        self.weight[idx] += weight;
        if let Some(variance) = &mut self.variance {
            // `weight·v` first: near 1 under noise weighting, where `weight²` can leave `f32`.
            variance[idx] += flux.weighted_variance * share * weight;
        }
        if let Some(scatter) = &mut self.scatter {
            let origin = &mut scatter.origin[idx];
            if origin.is_nan() {
                *origin = flux.value;
            }
            let offset = flux.value - *origin;
            scatter.squares[idx] += weight * offset * offset;
            scatter.shares[idx] += share;
            scatter.weighted_shares[idx] += weight * share;
        }
    }
}

#[cfg(test)]
mod test_internals {
    use common::Buffer2;

    use crate::drizzle::accumulator::output_sums::OutputSums;

    impl OutputSums {
        pub(crate) fn data(&self, channel: usize) -> &Buffer2<f32> {
            &self.channels[channel].data
        }

        pub(crate) fn weight(&self, channel: usize) -> &Buffer2<f32> {
            &self.channels[channel].weight
        }
    }
}

#[cfg(test)]
mod tests {
    use arrayvec::ArrayVec;
    use common::USize2;
    use imaginarium::ChannelLayout;

    use crate::drizzle::accumulator::frame_source::{Flux, Fluxes};
    use crate::drizzle::accumulator::output_sums::{DrizzledPlanes, OutputSums};
    use crate::drizzle::deposit::Deposit;
    use crate::image::flags::quality_flags::QualityFlags;
    use crate::stack_product::quality_planes::QualityPlanes;

    /// A drop of `value`, of a frame of `weight` over samples of unit variance at a weight of 1.
    fn drop_of(value: f32, weight: f32, carried: QualityFlags) -> Fluxes {
        Fluxes {
            values: ArrayVec::from_iter([Flux {
                value,
                weight,
                weighted_variance: 1.0,
            }]),
            color: None,
            carried: carried.byte(),
        }
    }

    /// Three frames over three pixels, in spans of two and one.
    ///
    /// Pixel 0 takes 2 whole at a weight of 1 and variance 1, and half of 5 at a weight of 2 and
    /// variance 1/2, so both weigh `w = 1`: a mean of 3.5, a weight of 2, and `Σw²v = 1 + 1/2`, an
    /// inverse variance of `4/1.5`. The scatter `Σw(y − ȳ)²` is 4.5 over a freedom of
    /// `Σa − Σwa/Σw = 1.5 − 1.5/2`, so `σ² = 6` and the mean's variance `6·1.5/4 = 2.25`.
    ///
    /// Pixel 1 takes a quarter each of 1 and 3 of one frame: a mean of 2, a weight of 0.5, an
    /// inverse variance of `0.25/(2/16) = 2`, a scatter of 0.5 over `0.5 − 0.125/0.5`, `σ² = 2`, and
    /// a variance of `2·0.125/0.25 = 1`. The frame counts once in its coverage. Pixel 2 is reached
    /// by a share of 0 alone, which deposits nothing, not its flag either.
    #[test]
    fn the_sums_are_each_pixels_mean_and_its_quality() {
        let size = USize2::new(3, 1);
        let deposit = Deposit::Channels(ChannelLayout::Mono);
        let mut sums = OutputSums::new(size, deposit, QualityPlanes::ALL);
        sums.keep_flags();
        let clean = QualityFlags::default();
        let frames = [
            vec![(drop_of(2.0, 1.0, clean), 0, 1.0)],
            vec![(drop_of(5.0, 2.0, clean), 0, 0.5)],
            vec![
                (drop_of(1.0, 1.0, QualityFlags::SATURATED), 1, 0.25),
                (drop_of(3.0, 1.0, clean), 1, 0.25),
                (drop_of(9.0, 1.0, QualityFlags::SATURATED), 2, 0.0),
            ],
        ];
        for drops in &frames {
            for (span_idx, mut span) in sums.spans(2).enumerate() {
                let span_drops = drops.iter().filter(|(_, idx, _)| idx / 2 == span_idx);
                for (fluxes, idx, share) in span_drops {
                    span.add(fluxes, idx % 2, *share);
                }
                span.count_frame();
            }
        }
        let DrizzledPlanes {
            pixels,
            weight,
            inverse_variance,
            dispersion,
            coverage,
            flags,
        } = sums.into_planes(frames.len());
        assert_eq!(pixels[0].pixels(), [3.5, 2.0, 0.0]);
        assert_eq!(weight[0].pixels(), [2.0, 0.5, 0.0]);
        assert_eq!(
            inverse_variance.unwrap()[0].pixels(),
            [(4.0 / 1.5) as f32, 2.0, 0.0]
        );
        let dispersion = dispersion.unwrap();
        assert_eq!(dispersion[0].pixels()[..2], [2.25, 1.0]);
        assert!(dispersion[0][2].is_nan());
        assert_eq!(coverage.unwrap()[0].pixels(), [2.0 / 3.0, 1.0 / 3.0, 0.0]);
        let flags = flags.unwrap();
        assert_eq!(
            [0, 1, 2].map(|idx| flags.at(idx)),
            [clean, QualityFlags::SATURATED, clean]
        );
    }
}
