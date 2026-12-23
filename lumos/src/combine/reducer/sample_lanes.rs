//! [`SampleLanes`]: the samples of eight pixels, as the gather leaves them.

use simd::{F32_LANES, F32x8, Isa, Mask};

use crate::combine::reducer::pixel_samples::{NoiseCols, PixelSamples};
use crate::scratch_pool;

/// The pixels gathered and reduced at once.
pub(crate) const LANES: usize = F32_LANES;

/// One figure for each of the pixels.
pub(crate) type Lanes = [f32; LANES];

/// The samples of [`LANES`] pixels, a row a frame: lane `l` of row `k` is frame `k`'s at pixel `l`.
#[derive(Debug, Default)]
pub(crate) struct SampleLanes {
    /// `+∞` where the frame gives the pixel no sample.
    pub(crate) values: Vec<Lanes>,
    /// 0 where the frame gives the pixel no sample.
    pub(crate) weights: Vec<Lanes>,
    pub(crate) noise: NoiseLanes,
    /// The samples each pixel has.
    pub(crate) counts: [usize; LANES],
}

/// Each sample's noise model, the columns of [`NoiseCols`] for [`LANES`] pixels: all 0, a model of
/// no noise, in a combine that gathers none, and 0 where a frame gives the pixel no sample.
#[derive(Debug, Default)]
pub(crate) struct NoiseLanes {
    pub(crate) bg: Vec<Lanes>,
    pub(crate) sky: Vec<Lanes>,
    pub(crate) per_unit: Vec<Lanes>,
}

impl NoiseLanes {
    /// Each pixel's sample of frame `idx`: its variance at `at`, as [`NoiseCols::variance_at`].
    #[inline(always)]
    pub(crate) fn variance<S: Isa>(&self, isa: S, idx: usize, at: S::F32) -> S::F32 {
        let above = (at - isa.load_f32(&self.sky[idx])).max(isa.splat_f32(0.0));
        isa.load_f32(&self.bg[idx]) + above * isa.load_f32(&self.per_unit[idx])
    }
}

/// Where `values` holds a sample: a finite one, as the gather refuses any other.
#[inline(always)]
pub(crate) fn present<S: Isa>(isa: S, values: S::F32) -> Mask<S> {
    values.abs().lanes_lt(isa.splat_f32(f32::INFINITY))
}

/// One pixel's samples taken out of a [`SampleLanes`], packed in frame order.
#[derive(Debug, Default)]
pub(crate) struct PixelColumn {
    values: Vec<f32>,
    weights: Vec<f32>,
    bg: Vec<f32>,
    sky: Vec<f32>,
    per_unit: Vec<f32>,
}

impl SampleLanes {
    /// The bytes [`Self::fit`] holds for `frame_count` frames.
    pub(crate) const fn heap_bytes(frame_count: usize) -> usize {
        frame_count.saturating_mul(5 * size_of::<Lanes>())
    }

    /// A row for each of `frame_count` frames, what they hold unspecified but for the noise, which
    /// stays 0 until something is gathered into it.
    pub(crate) fn fit(&mut self, frame_count: usize) {
        for column in self.columns_mut() {
            scratch_pool::fit_column(column, frame_count);
        }
    }

    pub(crate) const fn frame_count(&self) -> usize {
        self.values.len()
    }

    const fn columns_mut(&mut self) -> [&mut Vec<Lanes>; 5] {
        let Self {
            values,
            weights,
            noise: NoiseLanes { bg, sky, per_unit },
            ..
        } = self;
        [values, weights, bg, sky, per_unit]
    }

    /// Pixel `lane`'s samples, packed into `column`.
    pub(crate) fn pixel<'a>(&self, lane: usize, column: &'a mut PixelColumn) -> PixelSamples<'a> {
        column.clear();
        if self.counts[lane] == self.frame_count() {
            for (taken, lanes) in column.columns_mut().into_iter().zip(self.columns()) {
                taken.extend(lanes.iter().map(|row| row[lane]));
            }
            return column.samples();
        }
        for (idx, values) in self.values.iter().enumerate() {
            if values[lane] < f32::INFINITY {
                column.values.push(values[lane]);
                column.weights.push(self.weights[idx][lane]);
                column.bg.push(self.noise.bg[idx][lane]);
                column.sky.push(self.noise.sky[idx][lane]);
                column.per_unit.push(self.noise.per_unit[idx][lane]);
            }
        }
        debug_assert_eq!(column.values.len(), self.counts[lane]);
        column.samples()
    }

    /// The frame of the sample at `pos` of what [`Self::pixel`] packs for pixel `lane`.
    pub(crate) fn frame_at(&self, lane: usize, pos: usize) -> usize {
        if self.counts[lane] == self.frame_count() {
            return pos;
        }
        let there = |&frame: &usize| self.values[frame][lane] < f32::INFINITY;
        (0..self.frame_count())
            .filter(there)
            .nth(pos)
            .expect("the pixel holds the sample")
    }

    const fn columns(&self) -> [&Vec<Lanes>; 5] {
        let Self {
            values,
            weights,
            noise: NoiseLanes { bg, sky, per_unit },
            ..
        } = self;
        [values, weights, bg, sky, per_unit]
    }
}

impl PixelColumn {
    /// The bytes [`Self::reserve`] holds for `frame_count` frames.
    pub(crate) const fn heap_bytes(frame_count: usize) -> usize {
        frame_count.saturating_mul(5 * size_of::<f32>())
    }

    /// Emptied, with room for a pixel all of `frame_count` frames cover.
    pub(crate) fn reserve(&mut self, frame_count: usize) {
        self.clear();
        for column in self.columns_mut() {
            column.reserve_exact(frame_count);
        }
    }

    fn samples(&mut self) -> PixelSamples<'_> {
        PixelSamples {
            values: &mut self.values,
            weights: &self.weights,
            noise: Some(NoiseCols {
                bg: &self.bg,
                sky: &self.sky,
                per_unit: &self.per_unit,
            }),
        }
    }

    fn clear(&mut self) {
        for column in self.columns_mut() {
            column.clear();
        }
    }

    const fn columns_mut(&mut self) -> [&mut Vec<f32>; 5] {
        let Self {
            values,
            weights,
            bg,
            sky,
            per_unit,
        } = self;
        [values, weights, bg, sky, per_unit]
    }
}
