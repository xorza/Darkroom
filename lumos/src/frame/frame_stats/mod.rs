//! Per-frame robust statistics, with the white noise measured before any interpolation.

use arrayvec::ArrayVec;
use common::{Buffer2, par};
use imaginarium::PlanarDesc;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::frame::{Frame, Samples};
use crate::image::metadata::bg_split::BgSplit;
use crate::math::statistics;
use crate::math::statistics::median_mad::MedianMad;
use crate::math::statistics::radix_median::RadixMedian;
use crate::noise::ccd_noise::CcdNoise;
use crate::noise::mosaic_noise_measure::MosaicNoiseMeasure;
use crate::noise::mrs_noise::{self, NoisePlane, PixelGains};
use glam::USizeVec2;

/// Per-frame statistics, per slot: a channel, or a color of a mosaic, whose one channel holds three
/// colors of their own level and noise.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct FrameStats {
    /// Each slot's median over its pixels the source measured.
    pub(crate) medians: ArrayVec<f32, 3>,
    /// The white-noise variance where no flat amplified it, without the signal MAD includes, split
    /// by how a flat amplified it: per color of a mosaic by [`MosaicNoiseMeasure`], per color of
    /// the mosaic a demosaiced frame came from, or per channel by [`NoisePlane`]. Measured over the
    /// pixels no flag names; unflattened for a frame no flat divided.
    pub(crate) bg: ArrayVec<BgSplit, 3>,
    /// The level `bg` was measured at, in the same slots: each color's median of the
    /// mosaic, or each channel's median.
    pub(crate) sky: ArrayVec<f32, 3>,
    /// Each slot's robust spread over the same pixels as its median: noise and signal together.
    /// Measured only where a normalization scales frames one by one, which a drizzle of mosaics
    /// does ([`Spreads::Measured`]); `None` elsewhere.
    pub(crate) spread: Option<ArrayVec<SlotSpread, 3>>,
    pub(crate) quantization_sigma: Option<f32>,
    /// From [`ImageMetadata::electrons_per_unit`], when the source states its gain.
    ///
    /// [`ImageMetadata::electrons_per_unit`]: crate::image::metadata::image_metadata::ImageMetadata::electrons_per_unit
    pub(crate) electrons_per_unit: Option<f32>,
}

impl FrameStats {
    /// Measure each slot's median on `image`, and its white noise before any interpolation: per
    /// color on a mosaic; on a demosaiced frame the
    /// [`MosaicNoise`](crate::image::metadata::mosaic_noise::MosaicNoise) its demosaic measured,
    /// because the frame's own correlated pixels would understate it; elsewhere per channel.
    ///
    /// Pixels the source declared no measurement for are left out: the decoder fills a null with
    /// the frame's own median, so a large masked region would otherwise report the fill's level.
    /// Other whole-plane stages need no such exclusion: the fill yields no star peak or defect
    /// outlier, and normalization re-measures over the shared pixels once any frame is partially
    /// covering.
    pub(crate) fn measure(image: &Frame<impl Samples>) -> Self {
        Self::measure_as(image, Spreads::Skipped)
    }

    /// The most bytes [`Self::measure`] holds beside a frame of `desc` with `threads`
    /// workers: its noise first — a mosaic's by [`MosaicNoiseMeasure`], any other frame's by
    /// [`NoisePlane`] one channel at a time — then its levels, a mosaic's colors at once or a
    /// channel at a time.
    pub(crate) fn heap_bytes(desc: PlanarDesc, mosaic: Option<Mosaic>, threads: usize) -> usize {
        let size = desc.size();
        let noise = match mosaic {
            Some(mosaic) => MosaicNoiseMeasure::heap_bytes(size, mosaic),
            None => mrs_noise::heap_bytes(size, threads),
        };
        let slots_at_once = mosaic.as_ref().map_or(1, Mosaic::color_count);
        noise.max(slots_at_once * SlotSamples::heap_bytes(desc.width()))
    }

    /// [`Self::measure`], and with [`Spreads::Measured`] each slot's [`spread`](Self::spread) from
    /// the samples its median already took.
    pub(crate) fn measure_as(image: &Frame<impl Samples>, spreads: Spreads) -> Self {
        let desc = image.desc();
        let metadata = &image.metadata;
        let flags = image.flags();
        let excluded = |idx: usize| flags.is_some_and(|flags| flags.is_flagged(idx));
        let mosaic = image.sensor_pattern().and_then(CfaType::mosaic);
        let mosaic_noise = match mosaic {
            Some(mosaic) => Some(
                MosaicNoiseMeasure {
                    plane: image.channel(0),
                    mosaic,
                    flags,
                    flat_gain: image.flat_gain().map(|gain| &**gain),
                    quantization_sigma: metadata.derived.quantization_sigma(),
                }
                .measure(),
            ),
            None => metadata.derived.mosaic_noise().inspect(|_| {
                assert_eq!(
                    desc.channel_count(),
                    3,
                    "a frame's mosaic noise names its three channels"
                );
            }),
        };
        let bg: ArrayVec<BgSplit, 3> = match &mosaic_noise {
            Some(mosaic_noise) => ArrayVec::from(mosaic_noise.bg),
            // One channel at a time: each estimate spreads its tiles over the workers already, and
            // the plan charges one estimate's coefficients.
            None => (0..desc.channel_count())
                .map(|channel| {
                    let size = desc.size();
                    NoisePlane {
                        samples: image.channel(channel),
                        excluded,
                    }
                    .bg(image.flat_gain().map(|gain| PixelGains {
                        gain: move |idx| {
                            gain.at(
                                channel,
                                (idx % size.width) as f32,
                                (idx / size.width) as f32,
                            )
                        },
                        bins: gain.bins(channel),
                    }))
                })
                .collect(),
        };
        let nulls = flags.filter(|flags| flags.contains(QualityFlags::NO_DATA));
        let level = |channel: usize, color: Option<(Mosaic, usize)>| {
            SlotSamples {
                plane: image.channel(channel),
                color,
                nulls,
            }
            .level(spreads)
        };
        let levels: Vec<SlotLevel> = match mosaic {
            Some(mosaic) => par::into_iter(0..mosaic.color_count())
                .map(|color| level(0, Some((mosaic, color))))
                .collect(),
            None => (0..desc.channel_count())
                .map(|channel| level(channel, None))
                .collect(),
        };
        let medians: ArrayVec<f32, 3> = levels.iter().map(|level| level.median).collect();
        let spread = (spreads == Spreads::Measured).then(|| {
            levels
                .iter()
                .map(|level| level.spread.expect("measured with its spread"))
                .collect()
        });
        let sky = match &mosaic_noise {
            Some(mosaic_noise) => ArrayVec::from(mosaic_noise.sky),
            None => medians.clone(),
        };
        Self {
            medians,
            bg,
            sky,
            spread,
            quantization_sigma: match mosaic_noise {
                Some(mosaic_noise) => mosaic_noise.quantization_sigma,
                None => metadata.derived.quantization_sigma(),
            },
            electrons_per_unit: metadata.electrons_per_unit(),
        }
    }

    /// The white noise of a slot where no flat amplified it, raised to the quantization σ.
    pub(crate) fn slot_noise(&self, slot: usize) -> f32 {
        self.bg[slot]
            .sigma()
            .max(self.quantization_sigma.unwrap_or(0.0))
    }

    /// The noise model of one slot: a channel, or a color of a mosaic.
    pub(crate) fn ccd_noise(&self, slot: usize) -> CcdNoise {
        let step = self.quantization_sigma.unwrap_or(0.0);
        CcdNoise {
            bg: self.bg[slot],
            quantization_variance: step * step,
            sky: self.sky[slot],
            electrons_per_unit: self.electrons_per_unit,
        }
    }
}

/// Whether a measurement takes each slot's [`SlotSpread`] beside its median.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spreads {
    Skipped,
    Measured,
}

/// One slot's robust spread: σ from the MAD, and how many samples it was taken over, which its
/// standard error goes as.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct SlotSpread {
    pub(crate) sigma: f32,
    pub(crate) samples: usize,
}

/// One slot's level: its median, and its robust spread when asked for.
#[derive(Debug, Clone, Copy)]
struct SlotLevel {
    median: f32,
    spread: Option<SlotSpread>,
}

/// The samples of one slot: those of `plane`, or of one color of the mosaic it holds, less the
/// pixels `nulls` flags to hold no measurement.
#[derive(Debug, Clone, Copy)]
struct SlotSamples<'a> {
    plane: &'a Buffer2<f32>,
    color: Option<(Mosaic, usize)>,
    nulls: Option<&'a PixelFlags>,
}

impl SlotSamples<'_> {
    /// The samples' median, and with [`Spreads::Measured`] their σ from the MAD, each read twice
    /// from the plane rather than selected in a copy of it. Both 0 when the slot has no sample:
    /// such a frame contributes at none of them so the figures are never read, but the median of
    /// nothing would panic.
    fn level(self, spreads: Spreads) -> SlotLevel {
        let mut row = Vec::with_capacity(self.plane.width());
        let mut each_row = |read: &mut dyn FnMut(&mut [f32])| {
            for y in 0..self.plane.height() {
                self.read_row(y, &mut row);
                read(&mut row);
            }
        };
        let mut histogram = RadixMedian::default();
        let mut high = histogram.high_pass();
        each_row(&mut |samples| high.add_all(samples));
        let count = high.len();
        if count == 0 {
            return SlotLevel {
                median: 0.0,
                spread: (spreads == Spreads::Measured).then_some(SlotSpread {
                    sigma: 0.0,
                    samples: 0,
                }),
            };
        }
        let mut low = high.finish();
        each_row(&mut |samples| low.add_all(samples));
        let median = low.median();
        if spreads == Spreads::Skipped {
            return SlotLevel {
                median,
                spread: None,
            };
        }
        let mut high = histogram.high_pass();
        each_row(&mut |samples| {
            statistics::abs_deviation_inplace(samples, median);
            high.add_all(samples);
        });
        let mut low = high.finish();
        each_row(&mut |samples| {
            statistics::abs_deviation_inplace(samples, median);
            low.add_all(samples);
        });
        let stats = MedianMad {
            median,
            mad: low.median(),
            count,
        };
        SlotLevel {
            median,
            spread: Some(SlotSpread {
                sigma: stats.sigma(),
                samples: count,
            }),
        }
    }

    /// Replace `row` with the slot's samples of row `y`, a color's by its columns in turn: a median
    /// asks no order.
    fn read_row(self, y: usize, row: &mut Vec<f32>) {
        let width = self.plane.width();
        let start = y * width;
        let samples = &self.plane.pixels()[start..start + width];
        let measured = |x: usize| {
            self.nulls
                .is_none_or(|nulls| !nulls.at(start + x).intersects(QualityFlags::NO_DATA))
        };
        row.clear();
        let Some((mosaic, color)) = self.color else {
            match self.nulls {
                None => row.extend_from_slice(samples),
                Some(_) => row.extend((0..width).filter(|&x| measured(x)).map(|x| samples[x])),
            }
            return;
        };
        let period = mosaic.period();
        for first in 0..period.min(width) {
            if mosaic.slot_at(USizeVec2::new(first, y)) != color {
                continue;
            }
            let cols = (first..width).step_by(period);
            match self.nulls {
                None => row.extend(cols.map(|x| samples[x])),
                Some(_) => row.extend(cols.filter(|&x| measured(x)).map(|x| samples[x])),
            }
        }
    }

    /// What [`Self::level`] holds over a plane `width` wide: its histogram and a row.
    const fn heap_bytes(width: usize) -> usize {
        RadixMedian::HISTOGRAM_BYTES + width * size_of::<f32>()
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
