//! Choosing which correspondences a hypothesis is built from.
//!
//! Uniform random sampling wastes iterations on pairs the triangle vote found unconvincing. Two
//! guided phases come first, the top quarter by confidence then the top half, each sampled
//! weighted by confidence, so a good hypothesis is usually found early. Sampling is uniform after
//! them.
//!
//! The adaptive stop counts only the uniform iterations: its guarantee, an all-inlier sample drawn
//! with the configured confidence, is a statement about uniform sampling of the whole set. Counted
//! over guided iterations it would end a run whose samples never left the top quarter.

use common::Libm;
use common::Rng;

use crate::registration::ransac::ransac_config::RansacConfig;

/// The share of the pairs, by confidence, each guided phase samples from: the top quarter, then
/// the top half.
const GUIDED_POOL_FRACTIONS: [f64; 2] = [0.25, 0.50];

/// A minimal sample's largest size: a homography's four points, with room to spare.
const MAX_SAMPLE_SIZE: usize = 8;

/// One guided phase: the pairs it samples from, the most confident, and its iterations.
#[derive(Debug, Clone, Copy)]
struct GuidedPhase {
    pool_size: usize,
    iterations: usize,
}

/// Draws one estimation's minimal samples: the guided phases first, then uniform ones.
#[derive(Debug)]
pub(super) struct Sampler {
    rng: Rng,
    sample_size: usize,
    /// Each guided phase's pool and iterations: the configured length, held to the distinct samples
    /// the pool holds, as more would draw a sample again.
    phases: [GuidedPhase; GUIDED_POOL_FRACTIONS.len()],
    /// The pairs by descending confidence, ties in index order.
    by_confidence: Vec<usize>,
    /// Each pair's sampling weight, `(confidence + 0.1)²`, which favours the confident ones.
    weights: Vec<f64>,
    /// `0..n` between draws: a uniform draw shuffles its head and undoes the swaps after.
    shuffle: Vec<usize>,
    /// Each pool member's A-Res key, reused across the weighted draws.
    keys: Vec<(usize, f64)>,
}

impl Sampler {
    /// The sampler of minimal samples of `sample_size` over pairs at `confidences`, seeded and
    /// phased as `config` sets.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the sampling fraction of a pair count is non-negative"
    )]
    pub(super) fn new(confidences: &[f64], sample_size: usize, config: &RansacConfig) -> Self {
        debug_assert!(sample_size <= MAX_SAMPLE_SIZE);
        let mut by_confidence: Vec<usize> = (0..confidences.len()).collect();
        by_confidence.sort_by(|&a, &b| confidences[b].total_cmp(&confidences[a]));
        let n = confidences.len();
        let phases = GUIDED_POOL_FRACTIONS.map(|fraction| {
            let pool_size = ((n as f64 * fraction).ceil() as usize)
                .max(sample_size)
                .min(n);
            GuidedPhase {
                pool_size,
                iterations: guided_phase_iterations(pool_size, sample_size, config)
                    .min(distinct_samples(pool_size, sample_size)),
            }
        });
        Self {
            rng: Rng::seeded(config.seed),
            sample_size,
            phases,
            by_confidence,
            weights: confidences
                .iter()
                .map(|&c| (c + 0.1).libm_powi(2))
                .collect(),
            shuffle: Vec::new(),
            keys: Vec::new(),
        }
    }

    pub(super) fn guided_iterations(&self) -> usize {
        self.phases.iter().map(|phase| phase.iterations).sum()
    }

    /// The sample of `iteration`, numbered from 1, into `sample`.
    pub(super) fn draw(&mut self, iteration: usize, sample: &mut Vec<usize>) {
        let mut left = iteration - 1;
        for phase in self.phases {
            if left < phase.iterations {
                self.weighted(phase.pool_size, sample);
                return;
            }
            left -= phase.iterations;
        }
        self.uniform(sample);
    }

    /// A weighted sample of distinct pairs from the `pool_size` most confident, by Algorithm A-Res
    /// (Efraimidis and Spirakis 2006): each pair draws the key `u^(1/w)` and the largest keys win.
    /// `select_nth_unstable` partitions them in O(n). A pool no larger than a sample is taken
    /// whole.
    fn weighted(&mut self, pool_size: usize, sample: &mut Vec<usize>) {
        let k = self.sample_size;
        let pool = &self.by_confidence[..pool_size];
        sample.clear();
        if pool.len() <= k {
            sample.extend_from_slice(pool);
            return;
        }
        self.keys.clear();
        self.keys.extend(pool.iter().map(|&idx| {
            let u = self.rng.unit_f64();
            (idx, u.libm_powf(1.0 / self.weights[idx]))
        }));
        self.keys
            .select_nth_unstable_by(k - 1, |a, b| b.1.total_cmp(&a.1));
        sample.extend(self.keys[..k].iter().map(|&(idx, _)| idx));
    }

    /// A uniform sample of distinct pairs by a partial Fisher-Yates shuffle, O(k): the head of
    /// `shuffle` is shuffled, read, and its swaps undone, so `shuffle` is `0..n` again without a
    /// rebuild.
    fn uniform(&mut self, sample: &mut Vec<usize>) {
        let n = self.by_confidence.len();
        let k = self.sample_size;
        debug_assert!(k <= n, "Cannot sample {k} indices from {n}");
        if self.shuffle.len() != n {
            self.shuffle.clear();
            self.shuffle.extend(0..n);
        }
        sample.clear();
        let mut swap_targets = [0usize; MAX_SAMPLE_SIZE];
        for (i, target) in swap_targets[..k].iter_mut().enumerate() {
            let j = self.rng.idx(i..n);
            self.shuffle.swap(i, j);
            *target = j;
            sample.push(self.shuffle[i]);
        }
        for (i, &target) in swap_targets[..k].iter().enumerate().rev() {
            self.shuffle.swap(i, target);
        }
    }
}

/// The iterations of a guided phase over a pool of `pool` pairs: enough to draw an all-inlier
/// sample of `sample_size` with the configured confidence when half of the pool are inliers, the
/// pools a guided phase is worth its cost on.
fn guided_phase_iterations(pool: usize, sample_size: usize, config: &RansacConfig) -> usize {
    adaptive_iterations(
        pool.div_ceil(2),
        pool,
        sample_size,
        config.confidence,
        config.max_iterations,
    )
}

/// The iterations after which a sample of `sample_size` distinct pairs, all of them inliers, has
/// been drawn with `confidence`, `inliers` of the `pairs` being inliers:
/// `⌈ln(1 − confidence)/ln(1 − p)⌉` within `[1, max_iterations]`, where
/// `p = Π (inliers − i)/(pairs − i)` over the sample's draws `i`. Fewer inliers than a sample
/// draws are never one, and run every iteration. `confidence` lies in `(0, 1)`.
#[expect(
    clippy::cast_sign_loss,
    reason = "both logarithms are negative, so their quotient is positive"
)]
pub(super) fn adaptive_iterations(
    inliers: usize,
    pairs: usize,
    sample_size: usize,
    confidence: f64,
    max_iterations: usize,
) -> usize {
    debug_assert!(inliers <= pairs, "{inliers} inliers of {pairs} pairs");
    debug_assert!(
        confidence > 0.0,
        "a validated confidence lies in (0, 1), not {confidence}"
    );
    debug_assert!(
        confidence < 1.0,
        "a validated confidence lies in (0, 1), not {confidence}"
    );
    debug_assert!(max_iterations >= 1);
    if inliers < sample_size {
        return max_iterations;
    }
    let all_inliers: f64 = (0..sample_size)
        .map(|drawn| (inliers - drawn) as f64 / (pairs - drawn) as f64)
        .product();
    if all_inliers >= 1.0 {
        return 1;
    }
    let iterations = (1.0 - confidence).libm_ln() / (-all_inliers).libm_ln_1p();
    (iterations.ceil() as usize).clamp(1, max_iterations)
}

/// The distinct samples of `size` a pool of `pool` holds, `C(pool, size)`, saturating: a phase that
/// long already draws each about once.
fn distinct_samples(pool: usize, size: usize) -> usize {
    debug_assert!(size <= pool);
    (0..size).fold(1usize, |count, taken| {
        count.saturating_mul(pool - taken) / (taken + 1)
    })
}

#[cfg(test)]
mod tests;
