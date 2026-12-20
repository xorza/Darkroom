//! [`MatchIdxs`]: a reference star paired with a target star.

/// A reference star paired with a target star, by index into their slices. The bare pair shared by
/// everything that carries one: `PointMatch` adds the vote evidence, `StarMatch` the residual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchIdxs {
    pub reference: usize,
    pub target: usize,
}
