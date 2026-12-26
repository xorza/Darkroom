//! The variance of the median of normal samples.

use std::f64::consts::FRAC_PI_2;

/// The counts [`FACTORS`] states.
const MAX_SAMPLES: usize = 32;

/// `n · Var(median)` of `n` unit-normal samples, `n` from 1, to nine digits: the factor a mean's
/// variance `σ²/n` is multiplied by to give the median's. 1 for one or two samples, whose median
/// is their mean, rising toward `π/2` with the odd counts above the even ones: an odd median is one
/// order statistic, an even one the mean of two. By quadrature of the order statistics' densities,
/// the middle one's for an odd `n` and the joint density of the middle two for an even one
/// (Kenney & Keeping, *Mathematics of Statistics* II, §7.2); 1.346 at 3 and 1.193 at 4, as their
/// tables give.
const FACTORS: [f64; MAX_SAMPLES] = [
    1.000000000,
    1.000000000,
    1.346013314,
    1.192798481,
    1.434168308,
    1.288456025,
    1.473128031,
    1.345446895,
    1.494911532,
    1.383264451,
    1.508786769,
    1.410194387,
    1.518386935,
    1.430349916,
    1.525419781,
    1.446003651,
    1.530791884,
    1.458513532,
    1.535028526,
    1.468740996,
    1.538454855,
    1.477258944,
    1.541282814,
    1.484463248,
    1.543656426,
    1.490636252,
    1.545676960,
    1.495984757,
    1.547417690,
    1.500663711,
    1.548932941,
    1.504791509,
];

/// `n · Var(median)` of `n` unit-normal samples: [`FACTORS`]' up to [`MAX_SAMPLES`], and their
/// limit `π/2` past it, which is high by under 4.5 % at 34 samples and by a share that falls as
/// `1/n`.
///
/// # Panics
/// When `n` is 0.
pub(crate) fn median_variance_factor(n: usize) -> f64 {
    assert!(n > 0, "a median of no samples");
    FACTORS.get(n - 1).copied().unwrap_or(FRAC_PI_2)
}

#[cfg(test)]
mod tests {
    use common::Libm;

    use crate::math::normal;
    use crate::math::statistics::median_variance::median_variance_factor;

    /// The odd factors again, by Simpson quadrature of the middle order statistic's density,
    /// `n!/(k!)² Φᵏ(1 − Φ)ᵏ φ`, over ±10σ, where the tails hold nothing an f64 keeps; and the
    /// counts of one and two, whose median is a mean. Past the table the factor is its limit.
    #[test]
    fn the_odd_factors_are_the_middle_order_statistics_variance() {
        assert_eq!(median_variance_factor(1), 1.0);
        assert_eq!(median_variance_factor(2), 1.0);
        assert_eq!(median_variance_factor(33), std::f64::consts::FRAC_PI_2);
        let steps = 20_000u32;
        let h = 20.0 / f64::from(steps);
        for n in (3..=31).step_by(2) {
            let k = (n - 1) / 2;
            let ln_factorial = |m: usize| (1..=m).map(|i| (i as f64).libm_ln()).sum::<f64>();
            let ln_coefficient = ln_factorial(n) - 2.0 * ln_factorial(k);
            let density = |x: f64| {
                let cdf = normal::cdf(x);
                let ln_mass = ln_coefficient + k as f64 * (cdf * (1.0 - cdf)).libm_ln();
                x * x * ln_mass.libm_exp() * normal::pdf(x)
            };
            let simpson = (0..=steps)
                .map(|i| {
                    let weight = match i {
                        0 => 1.0,
                        i if i == steps => 1.0,
                        i if i % 2 == 1 => 4.0,
                        _ => 2.0,
                    };
                    weight * density(-10.0 + f64::from(i) * h)
                })
                .sum::<f64>()
                * h
                / 3.0;
            let factor = n as f64 * simpson;
            assert!(
                (factor - median_variance_factor(n)).abs() < 1e-8,
                "{n}: {factor} against {}",
                median_variance_factor(n)
            );
        }
    }

    /// The even factors again, from the joint density of the middle two order statistics `x < y`,
    /// `∝ Φ(x)^(k−1) (1 − Φ(y))^(k−1) φ(x) φ(y)` with `k = n/2`, as the mean of `((x + y)/2)²` over
    /// it, divided by the same sum of 1 for the constant. Of each `y` the moments of every `x`
    /// below are running sums, half of the cell on the diagonal in them, so 8000 steps over ±8σ
    /// give two integrals in one walk.
    #[test]
    fn the_even_factors_are_the_variance_of_the_middle_two_order_statistics_mean() {
        let steps = 8_000;
        let h = 16.0 / f64::from(steps);
        for k in 2..=16u8 {
            let n = 2 * k;
            let power = i32::from(k) - 1;
            let (mut mass, mut square) = (0.0, 0.0);
            // The sums of 1, `x` and `x²` over the cells below, by the density of `x`.
            let mut below = [0.0f64; 3];
            for step in 0..=steps {
                let at = -8.0 + f64::from(step) * h;
                let lower = normal::cdf(at).libm_powi(power) * normal::pdf(at);
                let upper = normal::cdf(-at).libm_powi(power) * normal::pdf(at);
                let cell = [lower, lower * at, lower * at * at];
                let [ones, firsts, seconds]: [f64; 3] =
                    std::array::from_fn(|moment| below[moment] + 0.5 * cell[moment]);
                mass += upper * ones;
                square += upper * (seconds + 2.0 * at * firsts + at * at * ones) / 4.0;
                below = std::array::from_fn(|moment| below[moment] + cell[moment]);
            }
            let factor = f64::from(n) * square / mass;
            let stated = median_variance_factor(n.into());
            assert!(
                (factor - stated).abs() < 1e-5,
                "{n}: {factor} against {stated}"
            );
        }
    }
}
