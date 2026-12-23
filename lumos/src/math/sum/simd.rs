//! The sum kernel: f32 samples widened into f64 lanes, folded once at the end.
//!
//! It splits a vector's eight samples into two f64 halves, accumulates each half in its own lanes,
//! adds the partial last vector zero-padded, and folds the halves' sum by
//! [`F64x4::reduce_sum`].

use simd::{F32_LANES, F32x8, F64x4, Isa, Kernel};

#[derive(Debug)]
pub(super) struct SumF32<'a>(pub(super) &'a [f32]);

impl Kernel for SumF32<'_> {
    type Output = f64;

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> f64 {
        let (chunks, tail) = self.0.as_chunks::<F32_LANES>();
        let mut sum = HalfSums::zero(isa);
        for chunk in chunks {
            sum.add(isa.load_f32(chunk));
        }
        sum.add(isa.load_f32_partial(tail));
        sum.total()
    }
}

#[derive(Debug, Clone, Copy)]
struct HalfSums<V> {
    low: V,
    high: V,
}

impl<V: F64x4> HalfSums<V> {
    #[inline(always)]
    fn zero<S: Isa<F64 = V>>(isa: S) -> Self {
        Self {
            low: isa.splat_f64(0.0),
            high: isa.splat_f64(0.0),
        }
    }

    #[inline(always)]
    fn add<F: F32x8<F64 = V>>(&mut self, samples: F) {
        let halves = samples.widen();
        self.low = self.low + halves.low;
        self.high = self.high + halves.high;
    }

    /// `(low + high)` folded: lanes `i` and `i + 4` of every vector meet first.
    #[inline(always)]
    fn total(self) -> f64 {
        (self.low + self.high).reduce_sum()
    }
}
