//! [`SmallN`]: the combine a pixel too few frames reached falls back to.

/// Where fewer than `min_frames` frames reach a pixel the rejection's statistics are unreliable,
/// so a [`Combine::RejectedMean`](crate::Combine::RejectedMean) combines the pixel by `fallback`
/// instead: at every pixel of a short stack, and at the pixels of a larger one that only some
/// frames cover, such as a mosaic's edges. `min_frames` is at least 2 and at most
/// [`Self::MAX_MIN_FRAMES`], which the configuration's validation enforces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmallN {
    pub min_frames: usize,
    pub fallback: Fallback,
}

/// How a pixel too few frames reached is combined: by nothing that rejects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    /// The median, which still rejects one outlier among three.
    Median,
    /// The plain weighted mean.
    Mean,
}

impl SmallN {
    /// The largest floor a fallback takes: past it a rejection's statistics are sound, and the
    /// median's small-sample variance factor is tabled up to it.
    pub const MAX_MIN_FRAMES: usize = 33;

    /// Fall back to the median below `min_frames` frames.
    pub const fn median_below(min_frames: usize) -> Self {
        Self {
            min_frames,
            fallback: Fallback::Median,
        }
    }

    /// Whether `count` frames are too few for the rejection.
    pub const fn falls_back(self, count: usize) -> bool {
        count < self.min_frames
    }

    /// How `count` samples combine where they are too few for the rejection; `None` where they are
    /// not. The median of one or two samples is their mean, whose variance is exact.
    pub(crate) const fn fallback_of(self, count: usize) -> Option<Fallback> {
        if !self.falls_back(count) {
            None
        } else if count <= 2 {
            Some(Fallback::Mean)
        } else {
            Some(self.fallback)
        }
    }
}
