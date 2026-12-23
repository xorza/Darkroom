use common::Libm;
use std::iter;

use crate::internals::test_rng::TestRng;
use crate::math::sum::simd::SumF32;
use crate::math::sum::{mean_f32, scalar, sum_f32};
use simd::IsaTier;

/// Lengths that straddle the one-vector gate and the vectors' remainders: under one vector,
/// exactly one, one past it, two vectors and one past, and well past.
const LENGTHS: [usize; 15] = [1, 2, 3, 4, 5, 7, 8, 9, 16, 17, 63, 64, 65, 257, 1000];

/// Cycles 1e6 against -1e6 so a running total cancels catastrophically, with small values between
/// that a narrow accumulator would lose entirely.
fn cancelling_values(len: usize) -> Vec<f32> {
    (0..len)
        .map(|idx| match idx % 4 {
            0 => 1e6,
            1 => 0.25,
            2 => -1e6,
            _ => 0.5,
        })
        .collect()
}

fn sequential_f64(values: &[f32]) -> f64 {
    values.iter().map(|&value| f64::from(value)).sum()
}

/// The vector kernel reassociates, so its f64 total is not bit-identical to a sequential one.
/// What it owes is the *rounded* result: an f64 accumulator carries n·2⁻⁵³ against f32's 2⁻²⁴
/// granularity, so a reassociated f64 sum has to round to the same f32 as the sequential one.
/// A tolerance here would pass an implementation accumulating in f32.
#[test]
fn sum_f32_rounds_to_the_same_f32_as_a_sequential_reference() {
    for len in LENGTHS {
        let values = cancelling_values(len);
        assert_eq!(
            sum_f32(&values) as f32,
            sequential_f64(&values) as f32,
            "len={len}"
        );
    }
}

/// The kernel computes the same f64 bits on every tier, at every length and not only past the
/// gate: the lane split, the padded last vector and the fold are one choice on every CPU.
#[test]
fn every_tier_sums_to_the_same_bits() {
    for len in LENGTHS {
        let values = cancelling_values(len);
        let sum = IsaTier::portable().run(SumF32(&values));
        for tier in IsaTier::supported() {
            assert_eq!(
                tier.run(SumF32(&values)).to_bits(),
                sum.to_bits(),
                "{tier} len={len}"
            );
        }
    }
}

/// The sum of `values` by Neumaier's compensated summation in f64: every addition's rounding error
/// carried in a second accumulator, which leaves it within `ε·|sum| + O(n·ε²)·Σ|xᵢ|` of the exact
/// total — orders of magnitude inside the reassociation bound it is the reference for.
fn exact_sum(values: &[f32]) -> f64 {
    let (mut sum, mut compensation) = (0.0f64, 0.0f64);
    for &value in values {
        let value = f64::from(value);
        let next = sum + value;
        compensation += if sum.abs() >= value.abs() {
            (sum - next) + value
        } else {
            (value - next) + sum
        };
        sum = next;
    }
    sum + compensation
}

/// Reassociating an f64 sum moves it by at most `(n − 1)·ε·Σ|xᵢ|` (Higham, *Accuracy and
/// Stability*, §4.2) from the exact total, whatever the order — the bound the kernel's lane split
/// must keep. The fixture spreads its magnitudes over twenty decades, so f64 partial sums do round:
/// the sequential sum is off the exact one, and the bound is not met by exactness alone. An f32
/// accumulator would be off by `n·2⁻²⁴` relative and fail it.
#[test]
fn sum_f32_stays_within_reassociation_error_of_the_exact_sum() {
    let mut rng = TestRng::new(17);
    let values: Vec<f32> = (0..10_000)
        .map(|i| (rng.next_f32() - 0.3) * 10f32.libm_powi(i % 20 - 10))
        .collect();
    let exact = exact_sum(&values);
    assert_ne!(
        sequential_f64(&values),
        exact,
        "the fixture's f64 sums round"
    );
    let absolute: f64 = values.iter().map(|&v| f64::from(v).abs()).sum();
    let bound = (values.len() - 1) as f64 * f64::EPSILON * absolute;
    for (path, total) in [
        ("sum_f32", sum_f32(&values)),
        ("scalar", scalar::sum_f32(&values)),
    ] {
        let error = (total - exact).abs();
        assert!(error <= bound, "{path}: {error:e} past {bound:e}");
    }
}

/// A wide accumulator recovers small values a naive f32 sum drops on the floor. Naive f32 would
/// give 1e6 + 0.1 == 1e6 ten thousand times over, then 1e6 - 1e6 == 0.
#[test]
fn sum_f32_recovers_values_a_narrow_accumulator_would_lose() {
    let mut values = vec![1e6f32];
    values.extend(iter::repeat_n(0.1f32, 10_000));
    values.push(-1e6f32);

    // 10 000 × the f32 nearest 0.1: every partial sum spans 2²⁰ down to 0.1's last bit at 2⁻²⁷, 47
    // bits, so f64 holds each one exactly and the total is exact.
    assert_eq!(sum_f32(&values), f64::from(0.1f32) * 10_000.0);
}

/// 100k ones is exactly representable at every partial sum, so any correct accumulator is exact.
#[test]
fn sum_f32_is_exact_on_exactly_representable_input() {
    let n = 100_000;
    assert_eq!(sum_f32(&vec![1.0f32; n]), n as f64);
    assert_eq!(sum_f32(&[]), 0.0);
}

/// `mean_f32` divides an f64 accumulation once and rounds once.
#[test]
fn mean_f32_matches_a_rounded_f64_reference_at_every_length() {
    for len in LENGTHS {
        let values = cancelling_values(len);
        let expected = (sequential_f64(&values) / len as f64) as f32;
        assert_eq!(mean_f32(&values), expected, "len={len}");
    }
}

/// Rounding once beats rounding twice, so `mean_f32` must not be reachable as `sum` then divide.
/// Exact mean is 0.47267352491617204; one rounding gives 0.472673535 (bits 1056047684), two give
/// 0.472673506 (bits 1056047683).
#[test]
fn mean_f32_rounds_once_not_twice() {
    let values = [
        0.986_467_06_f32,
        0.682_723_05,
        0.380_441_3,
        0.230_751_51,
        0.082_984_69,
    ];
    let once = mean_f32(&values);
    let twice = (sum_f32(&values) as f32) / values.len() as f32;
    assert_ne!(
        once.to_bits(),
        twice.to_bits(),
        "witness no longer distinguishes one rounding from two"
    );

    let exact = sequential_f64(&values) / values.len() as f64;
    assert!(
        (f64::from(once) - exact).abs() < (f64::from(twice) - exact).abs(),
        "rounding once must land closer to the exact mean than rounding twice"
    );
}

/// The screen is a `debug_assert!`: a release build drops it and the call returns NaN.
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "empty slice")]
fn mean_rejects_an_empty_slice() {
    let _ = mean_f32(&[]);
}
