//! [`ChanceTest`]: whether a fit's pairs are more than two unrelated fields would give.

use std::f64::consts::PI;

use common::Libm;

/// What a random field would give a fit: each of `in_reach` predicted stars finds one of its stars
/// within `radius` with the chance `p = 1 − exp(−π·radius²·density)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ChanceTest {
    /// The reference stars the fit predicts inside the target's field.
    pub(crate) in_reach: usize,
    /// The largest residual of the fit's pairs, in pixels, at least [`Self::MIN_RADIUS`].
    pub(crate) radius: f64,
    /// Target stars per square pixel.
    pub(crate) density: f64,
}

impl ChanceTest {
    /// The least radius, in pixels: a few pairs fit some transform to any precision, which says
    /// nothing of the field.
    pub(crate) const MIN_RADIUS: f64 = 0.05;

    /// The score a fit needs. Of two unrelated fields registration keeps the transform with the
    /// most pairs of all it tries, so the best of chance is far above one draw's: over fields of
    /// 500 to 20 000 stars it reached 30, and a true pair of frames of 1000 stars no less than 544.
    const MIN_SCORE: f64 = 40.0;

    /// Whether `pairs` of the stars in reach are more than chance gives: `n·KL(k/n ‖ p)`, the
    /// exponent of the binomial tail's Chernoff bound, against [`Self::MIN_SCORE`].
    pub(crate) fn passes(&self, pairs: usize) -> bool {
        debug_assert!(pairs <= self.in_reach, "a pair's prediction is in reach");
        let (n, p) = (self.in_reach as f64, self.probability());
        let found = pairs as f64 / n;
        if found <= p {
            return false;
        }
        let term = |share: f64, by_chance: f64| {
            if share > 0.0 {
                share * (share / by_chance).libm_ln()
            } else {
                0.0
            }
        };
        n * (term(found, p) + term(1.0 - found, 1.0 - p)) >= Self::MIN_SCORE
    }

    /// The pairs a random field gives on average.
    pub(crate) fn expected(&self) -> f64 {
        self.in_reach as f64 * self.probability()
    }

    fn probability(&self) -> f64 {
        -(-PI * self.radius * self.radius * self.density).libm_exp_m1()
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use common::Libm;

    use crate::registration::chance_test::ChanceTest;

    /// A field where a star finds a neighbour with the chance `p`: at radius 1 the density is
    /// `−ln(1 − p)/π`.
    fn with_chance(in_reach: usize, p: f64) -> ChanceTest {
        ChanceTest {
            in_reach,
            radius: 1.0,
            density: -(-p).libm_ln_1p() / PI,
        }
    }

    /// The score is `n·(f·ln(f/p) + (1 − f)·ln((1 − f)/(1 − p)))`. Every one of 8 stars at p 0.005
    /// scores `8·ln 200 = 42.39` and passes; at 0.01, `8·ln 100 = 36.84`, and does not; 9 at 0.01
    /// score 41.4 and pass. Of 100 at p 0.1, 35 score `100·(0.35·ln 3.5 + 0.65·ln(0.65/0.9)) =
    /// 22.7`, 45 score `100·(0.45·ln 4.5 + 0.55·ln(0.55/0.9)) = 40.6`. Fewer pairs than chance
    /// gives never pass, however far below it.
    #[test]
    fn a_fit_passes_past_what_chance_gives() {
        assert!(with_chance(8, 0.005).passes(8));
        assert!(!with_chance(8, 0.01).passes(8));
        assert!(with_chance(9, 0.01).passes(9));
        assert!(!with_chance(100, 0.1).passes(35));
        assert!(with_chance(100, 0.1).passes(45));
        assert!(!with_chance(100, 0.1).passes(44));
        assert!(!with_chance(1000, 0.9).passes(10));
        assert!((with_chance(100, 0.1).expected() - 10.0).abs() < 1e-12);
    }

    /// The chance grows with the radius and the density: 8 of 8 pass within 0.05 px at 1e-4 stars a
    /// square pixel, `p = 7.9e-7`, and not within 20 px, `p = 0.118`, nor within 0.5 px at a star
    /// a square pixel, `p = 0.544`.
    #[test]
    fn the_chance_is_of_the_radius_and_the_density() {
        let test = |radius, density| ChanceTest {
            in_reach: 8,
            radius,
            density,
        };
        assert!(test(0.05, 1e-4).passes(8));
        assert!(!test(20.0, 1e-4).passes(8));
        assert!(!test(0.5, 1.0).passes(8));
    }
}
