//! [`FrameGate`]: where the combine gathers one frame's samples over a chunk, and at what
//! confidence.

use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::pixel_group::PixelGroup;
use crate::combine::pixel_coverage::PixelCoverage;
use crate::combine::reducer::sample_lanes::{LANES, Lanes};
use crate::frame::frame_quality::FrameQuality;
use crate::image::flags::quality_flags::QualityFlags;

/// One frame's quality over a chunk of pixels: whether its sample at each is gathered, the
/// confidence that divides the sample's noise there, and the weight that multiplies its frame's.
/// The one reading of a frame's quality, which the combine, its coverage plane and normalization's
/// common domain all gather by, so the three describe one set of frames at every pixel.
#[derive(Debug, Clone, Copy)]
pub(crate) enum FrameGate<'a> {
    /// Every pixel, at unit confidence: a frame that carries no frame quality.
    Everywhere,
    /// Where the coverage clears [`PixelCoverage`]'s floor, at the confidence beside it.
    Planes {
        coverage: &'a [f32],
        confidence: &'a [f32],
    },
    /// Where the flags hold none of `excluded`, at unit confidence.
    Mask {
        flags: &'a [u8],
        excluded: QualityFlags,
    },
    /// Where drops landed, a positive `weight`, at the drops' Kish size, weighted by their sum.
    Drizzled {
        weight: &'a [f32],
        confidence: &'a [f32],
    },
}

/// One frame at the pixels of a [`PixelGroup`]. Where it is not gathered, the figures beside
/// `there` say nothing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GateLanes {
    pub(crate) there: [bool; LANES],
    pub(crate) confidences: Lanes,
    /// The factor that multiplies the frame's weight in the mean: 1 but for a drizzled frame,
    /// whose drops weigh what they deposited there.
    pub(crate) weights: Lanes,
    /// [`PixelCoverage::well_supported`]; a frame that is not interpolated always is.
    pub(crate) well_supported: [bool; LANES],
}

impl<'a> FrameGate<'a> {
    /// A frame's gate over `chunk`, in `channel`.
    pub(crate) fn of_chunk(chunk: &FrameChunk<'a>, channel: usize) -> Self {
        match &chunk.quality {
            FrameQuality::None => Self::Everywhere,
            &FrameQuality::Planes {
                coverage,
                confidence,
            } => Self::Planes {
                coverage,
                confidence,
            },
            FrameQuality::Mask { excluded } => Self::Mask {
                flags: chunk
                    .flags
                    .expect("a masked frame stores the flags its mask reads"),
                excluded: *excluded,
            },
            FrameQuality::Drizzled { .. } => {
                let drops = chunk
                    .quality
                    .drops(channel)
                    .expect("a drizzled frame holds its drops");
                Self::Drizzled {
                    weight: drops.weight,
                    confidence: drops.confidence,
                }
            }
        }
    }

    /// Whether the sample at `idx` of the chunk is gathered.
    #[inline]
    pub(crate) fn contributes(&self, idx: usize) -> bool {
        match self {
            Self::Everywhere => true,
            Self::Planes { coverage, .. } => PixelCoverage::new(coverage[idx]).contributes(),
            Self::Mask { flags, excluded } => {
                !QualityFlags::from_byte(flags[idx]).intersects(*excluded)
            }
            Self::Drizzled { weight, .. } => weight[idx] > 0.0,
        }
    }

    /// The samples at `group`, each gathered where [`Self::contributes`] says.
    ///
    /// A pair that agrees on where the frame has data — the invariant
    /// [`FrameQuality`] documents — gives every gathered sample a positive confidence.
    #[inline]
    pub(crate) fn lanes(&self, group: &PixelGroup) -> GateLanes {
        const WHOLE: GateLanes = GateLanes {
            there: [true; LANES],
            confidences: [1.0; LANES],
            weights: [1.0; LANES],
            well_supported: [true; LANES],
        };
        match self {
            Self::Everywhere => WHOLE,
            Self::Planes {
                coverage,
                confidence,
            } => {
                let coverage = group.read(coverage).map(PixelCoverage::new);
                GateLanes {
                    there: coverage.map(PixelCoverage::contributes),
                    confidences: group.read(confidence),
                    well_supported: coverage.map(PixelCoverage::well_supported),
                    ..WHOLE
                }
            }
            Self::Mask { flags, excluded } => GateLanes {
                there: group
                    .read(flags)
                    .map(|byte| !QualityFlags::from_byte(byte).intersects(*excluded)),
                ..WHOLE
            },
            Self::Drizzled { weight, confidence } => {
                let weights = group.read(weight);
                GateLanes {
                    there: weights.map(|weight| weight > 0.0),
                    confidences: group.read(confidence),
                    weights,
                    ..WHOLE
                }
            }
        }
    }

    pub(crate) const fn everywhere(&self) -> bool {
        matches!(self, Self::Everywhere)
    }
}

#[cfg(test)]
mod internals {
    use crate::combine::frame_read::frame_gate::FrameGate;
    use crate::combine::frame_read::pixel_group::PixelGroup;

    impl FrameGate<'_> {
        /// The confidence of the sample at `idx` of the chunk, `None` where it is not gathered,
        /// which both readings of the gate agree on.
        pub(crate) fn confidence(&self, idx: usize) -> Option<f32> {
            let lanes = self.lanes(&PixelGroup::new(idx, &[0]));
            assert_eq!(lanes.there[0], self.contributes(idx));
            lanes.there[0].then_some(lanes.confidences[0])
        }
    }
}
