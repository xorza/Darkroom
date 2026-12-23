//! The steps of a clip, each over eight pixels at once.
//!
//! A column's slot holds a finite sample while its pixel keeps it, `+∞` where the frame has none
//! or the clip cut it above the band, and `−∞` where the clip cut it below: so the cut and absent
//! samples sort to the ends they left by. Each step does to every lane what the scalar pass does
//! to one pixel, in the same order, so it keeps the same samples.

use simd::{F32x8, Isa, Kernel, Mask8};

use crate::combine::reducer::sample_lanes::{self, LANES, Lanes, NoiseLanes};
use crate::combine::rejection::batch::sort_network::{MedianNetwork, SortNetwork};
use crate::combine::rejection::end_counts::EndCounts;
use crate::combine::rejection::sigma_bounds::SigmaBounds;

/// Run `network` over `columns`.
#[inline(always)]
fn exchange<S: Isa>(isa: S, network: &SortNetwork, columns: &mut [Lanes]) {
    debug_assert_eq!(columns.len(), network.count());
    for &(low, high) in network.comparators() {
        let (low, high) = (low as usize, high as usize);
        let a = isa.load_f32(&columns[low]);
        let b = isa.load_f32(&columns[high]);
        a.min(b).store(&mut columns[low]);
        a.max(b).store(&mut columns[high]);
    }
}

/// The two middle samples of each column of `values`, by [`MedianNetwork::ranks`]; what it holds of
/// them is left in `work`.
#[derive(Debug)]
pub(super) struct Middles<'a> {
    pub(super) values: &'a [Lanes],
    pub(super) network: &'a MedianNetwork,
    pub(super) work: &'a mut [Lanes],
}

impl Kernel for Middles<'_> {
    type Output = [Lanes; 2];

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> [Lanes; 2] {
        let zero = isa.splat_f32(0.0);
        let mut pad = isa.splat_f32(f32::INFINITY);
        for (values, work) in self.values.iter().zip(&mut *self.work) {
            let values = isa.load_f32(values);
            let present = sample_lanes::present(isa, values);
            present.select(values, pad).store(work);
            pad = present.select(pad, zero - pad);
        }
        exchange(isa, &self.network.network, self.work);
        MedianNetwork::ranks(self.work.len()).map(|rank| self.work[rank])
    }
}

/// Sort each column of `columns`.
#[derive(Debug)]
pub(super) struct Sort<'a> {
    pub(super) columns: &'a mut [Lanes],
    pub(super) network: &'a SortNetwork,
}

impl Kernel for Sort<'_> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        exchange(isa, self.network, self.columns);
    }
}

/// What a residual is written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Residual {
    Magnitude,
    /// With its sign, a cut or absent sample at the end it left by.
    Signed,
}

/// Each sample's deviation from `centre`, carried to the least noisy sample's scale: into `ratios`
/// what carries it there, into `residuals` the deviation times that.
#[derive(Debug)]
pub(super) struct Standardize<'a> {
    pub(super) values: &'a [Lanes],
    pub(super) noise: &'a NoiseLanes,
    pub(super) centre: Lanes,
    /// The least σ a sample has at the centre.
    pub(super) resolution: Lanes,
    pub(super) residual: Residual,
    pub(super) ratios: &'a mut [Lanes],
    pub(super) residuals: &'a mut [Lanes],
}

#[derive(Debug, Clone, Copy)]
pub(super) struct NoiseSummary {
    /// The least σ among each pixel's samples, `+∞` with none.
    pub(super) least_sigma: Lanes,
    /// Their model variances' sum.
    pub(super) variance_sum: Lanes,
}

impl Kernel for Standardize<'_> {
    type Output = NoiseSummary;

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> NoiseSummary {
        let centre = isa.load_f32(&self.centre);
        let resolution = isa.load_f32(&self.resolution);
        let mut least = isa.splat_f32(f32::INFINITY);
        let mut variance_sum = isa.splat_f32(0.0);
        for (idx, (values, ratio)) in self.values.iter().zip(&mut *self.ratios).enumerate() {
            let present = sample_lanes::present(isa, isa.load_f32(values));
            let variance = self.noise.variance(isa, idx, centre);
            let sigma = variance.sqrt().max(resolution);
            least = present.select(least.min(sigma), least);
            variance_sum = variance_sum + present.keep(variance);
            sigma.store(ratio);
        }
        for ((values, ratio), residual) in self
            .values
            .iter()
            .zip(&mut *self.ratios)
            .zip(self.residuals)
        {
            let values = isa.load_f32(values);
            let to_least = least / isa.load_f32(ratio);
            to_least.store(ratio);
            let scaled = (values - centre) * to_least;
            let written = match self.residual {
                Residual::Magnitude => scaled.abs(),
                Residual::Signed => scaled,
            };
            sample_lanes::present(isa, values)
                .select(written, values)
                .store(residual);
        }
        NoiseSummary {
            least_sigma: least.to_array(),
            variance_sum: variance_sum.to_array(),
        }
    }
}

/// A band of a [`SampleBand`](crate::combine::rejection::pass::SampleBand) for each pixel.
#[derive(Debug, Clone, Copy)]
pub(super) struct Band {
    pub(super) centre: Lanes,
    pub(super) low: Lanes,
    pub(super) high: Lanes,
    pub(super) tolerance_floor: Lanes,
}

impl Band {
    /// The band that keeps every sample of every pixel.
    pub(super) const OPEN: Self = Self {
        centre: [0.0; LANES],
        low: [f32::INFINITY; LANES],
        high: [f32::INFINITY; LANES],
        tolerance_floor: [0.0; LANES],
    };

    pub(super) const fn close(
        &mut self,
        lane: usize,
        centre: f32,
        bounds: SigmaBounds,
        unit: f32,
        tolerance_floor: f32,
    ) {
        self.centre[lane] = centre;
        self.low[lane] = bounds.low * unit;
        self.high[lane] = bounds.high * unit;
        self.tolerance_floor[lane] = tolerance_floor;
    }
}

/// Cut from `values` the samples outside `band`, whose deviations `ratios` carry to its scale.
#[derive(Debug)]
pub(super) struct Cut<'a> {
    pub(super) values: &'a mut [Lanes],
    pub(super) ratios: &'a [Lanes],
    pub(super) band: Band,
}

/// How many samples a [`Cut`] took from each pixel, below its band and above it.
#[derive(Debug, Clone, Copy)]
pub(super) struct CutCounts {
    pub(super) low: Lanes,
    pub(super) high: Lanes,
}

impl CutCounts {
    #[expect(
        clippy::cast_sign_loss,
        reason = "a sum of ones, exact up to 2²⁴ samples"
    )]
    pub(super) const fn of(&self, lane: usize) -> EndCounts {
        EndCounts {
            low: self.low[lane] as usize,
            high: self.high[lane] as usize,
        }
    }
}

impl Kernel for Cut<'_> {
    type Output = CutCounts;

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> CutCounts {
        let zero = isa.splat_f32(0.0);
        let one = isa.splat_f32(1.0);
        let infinity = isa.splat_f32(f32::INFINITY);
        let centre = isa.load_f32(&self.band.centre);
        let low = isa.load_f32(&self.band.low);
        let high = isa.load_f32(&self.band.high);
        let tolerance_floor = isa.load_f32(&self.band.tolerance_floor);
        let (mut cut_low, mut cut_high) = (zero, zero);
        for (values, ratio) in self.values.iter_mut().zip(self.ratios) {
            let samples = isa.load_f32(values);
            let deviation = samples - centre;
            let below = deviation.lanes_lt(zero);
            let past = (deviation.abs() - tolerance_floor) * isa.load_f32(ratio);
            let cut = past
                .lanes_gt(below.select(low, high))
                .and(sample_lanes::present(isa, samples));
            let counted = cut.keep(one);
            cut_low = cut_low + below.keep(counted);
            cut_high = cut_high + below.select(zero, counted);
            cut.select(below.select(zero - infinity, infinity), samples)
                .store(values);
        }
        CutCounts {
            low: cut_low.to_array(),
            high: cut_high.to_array(),
        }
    }
}
