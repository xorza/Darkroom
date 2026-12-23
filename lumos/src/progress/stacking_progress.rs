//! [`StackingProgress`]: one progress report of a stacking run, and the stage it belongs to.

#[derive(Debug, Clone)]
pub struct StackingProgress {
    pub cur: usize,
    pub total: usize,
    pub stage: StackingStage,
}

/// The pass a [`StackingProgress`] report belongs to.
///
/// One variant per pass that walks a countable set, so `cur`/`total` mean one thing within a
/// stage. Each stage reports once per unit it completes, in order. A run emits only the stages its
/// work needs, not those of the function called: both front ends report `Preparing`, then
/// `Registering` unless a named reference takes each light through all of it in one pass, and a
/// statistical combine reports `Loading` and `Combining`. A drizzle reports `Registering`, for the
/// warps of its registered stack, then `Combining`, then `Drizzling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackingStage {
    /// Turning inputs into frames with detected stars: decoding, calibrating and demosaicing where
    /// the input is raw, and detecting each frame's stars either way. Counted in frames.
    ///
    /// One stage rather than one per activity because it is one pass: the raw path detects while
    /// the decoded frame is in hand. A frame counts once it is parked; in the one-pass schedule
    /// that is after its registration and warp, which report no stage of their own.
    Preparing,
    /// Registering each frame against the reference and warping it into place. Counted in
    /// frames; the reference itself is not among them, but where every frame came with its warp.
    Registering,
    /// Reading frames into the combine's cache, spilling them to disk on the streaming tier.
    /// Counted in frames.
    Loading,
    /// Walking the output in row chunks and reducing the frames into it. Counted in
    /// chunk-channel pairs, not frames. Where trails grow, the chunks that hold one are walked again,
    /// counted anew.
    Combining,
    /// Accumulating frames into the drizzle grid. Counted in frames.
    Drizzling,
}
