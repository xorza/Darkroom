//! The weighted means of eight pixels at once, with their quality.
//!
//! [`CombinedSample::of_survivors`] is its reference: each lane sums its pixel's samples in the
//! same order, so a pixel's sample is the same bits either way.

use std::array;

use simd::{F32x8, F64x4, Halves, Isa, Kernel, Mask8};

use crate::combine::reducer::combined_sample::{CombinedSample, SurvivorSums, weighted_mean};
use crate::combine::reducer::sample_lanes::{self, LANES, Lanes, NoiseLanes, SampleLanes};
use crate::combine::reducer::sample_quality::SampleQuality;

/// The weighted mean of each pixel's samples that `kept` holds as finite, `counts` of them, with
/// `quality` beside it. A pixel with none reads as [`CombinedSample::uncovered`].
pub(crate) fn of_kept(
    samples: &SampleLanes,
    kept: &[Lanes],
    counts: [usize; LANES],
    quality: SampleQuality,
) -> [CombinedSample; LANES] {
    let Weighed { weight, weighted } = WeighedSums {
        values: kept,
        weights: &samples.weights,
    }
    .dispatch();
    let value: Lanes = array::from_fn(|lane| weighted_mean(weighted[lane], weight[lane]));
    if quality == SampleQuality::ValueOnly {
        return array::from_fn(|lane| {
            if counts[lane] == 0 {
                CombinedSample::uncovered()
            } else {
                CombinedSample::value_only(value[lane])
            }
        });
    }
    let Scatter { variance, squares } = ScatterSums {
        values: kept,
        weights: &samples.weights,
        noise: &samples.noise,
        centre: value,
    }
    .dispatch();
    array::from_fn(|lane| {
        if counts[lane] == 0 {
            return CombinedSample::uncovered();
        }
        let sums = SurvivorSums {
            count: counts[lane],
            weight: weight[lane],
            weighted_variance: variance[lane],
            weighted_squares: squares[lane],
        };
        CombinedSample::of_sums(value[lane], sums)
    })
}

/// The weight of all of each pixel's samples together.
pub(crate) fn weight_sums(samples: &SampleLanes) -> [f64; LANES] {
    WeighedSums {
        values: &samples.values,
        weights: &samples.weights,
    }
    .dispatch()
    .weight
}

/// A pixel's figure in f64, for each pixel.
type WideLanes = [f64; LANES];

/// `Σwᵢ` and `Σwᵢxᵢ` over the samples `values` keeps.
#[derive(Debug)]
struct WeighedSums<'a> {
    values: &'a [Lanes],
    weights: &'a [Lanes],
}

#[derive(Debug, Clone, Copy)]
struct Weighed {
    weight: WideLanes,
    weighted: WideLanes,
}

impl Kernel for WeighedSums<'_> {
    type Output = Weighed;

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> Weighed {
        let zero = isa.splat_f64(0.0);
        let mut weight = Halves {
            low: zero,
            high: zero,
        };
        let mut weighted = weight;
        for (values, weights) in self.values.iter().zip(self.weights) {
            let values = isa.load_f32(values);
            let present = sample_lanes::present(isa, values);
            let x = present.keep(values).widen();
            let w = present.keep(isa.load_f32(weights)).widen();
            weight.low = weight.low + w.low;
            weight.high = weight.high + w.high;
            weighted.low = weighted.low + w.low * x.low;
            weighted.high = weighted.high + w.high * x.high;
        }
        Weighed {
            weight: joined(weight),
            weighted: joined(weighted),
        }
    }
}

/// `Σwᵢ²vᵢ` and `Σwᵢ(xᵢ − c)²` about `centre` over the samples `values` keeps.
#[derive(Debug)]
struct ScatterSums<'a> {
    values: &'a [Lanes],
    weights: &'a [Lanes],
    noise: &'a NoiseLanes,
    centre: Lanes,
}

#[derive(Debug, Clone, Copy)]
struct Scatter {
    variance: WideLanes,
    squares: WideLanes,
}

impl Kernel for ScatterSums<'_> {
    type Output = Scatter;

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> Scatter {
        let zero = isa.splat_f64(0.0);
        let centre = isa.load_f32(&self.centre);
        let mean = centre.widen();
        let mut variances = Halves {
            low: zero,
            high: zero,
        };
        let mut squares = variances;
        for (idx, (values, weights)) in self.values.iter().zip(self.weights).enumerate() {
            let values = isa.load_f32(values);
            let present = sample_lanes::present(isa, values);
            // The mean itself where there is no sample, which deviates by 0.
            let x = present.select(values, centre).widen();
            let w = present.keep(isa.load_f32(weights)).widen();
            let v = self.noise.variance(isa, idx, centre).widen();
            let (low, high) = (x.low - mean.low, x.high - mean.high);
            squares.low = squares.low + w.low * low * low;
            squares.high = squares.high + w.high * high * high;
            variances.low = variances.low + w.low * w.low * v.low;
            variances.high = variances.high + w.high * w.high * v.high;
        }
        Scatter {
            variance: joined(variances),
            squares: joined(squares),
        }
    }
}

#[inline(always)]
fn joined<V: F64x4>(halves: Halves<V>) -> WideLanes {
    let ([a, b, c, d], [e, f, g, h]) = (halves.low.to_array(), halves.high.to_array());
    [a, b, c, d, e, f, g, h]
}
