//! [`FrameGate`]: where the combine gathers one frame's samples over a chunk, and at what
//! confidence.

use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::pixel_coverage::PixelCoverage;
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GateSample {
    pub(crate) confidence: f32,
    /// The factor that multiplies the frame's weight in the mean: 1 but for a drizzled frame,
    /// whose drops weigh what they deposited there.
    pub(crate) weight: f32,
    /// [`PixelCoverage::well_supported`]; a frame that is not interpolated always is.
    pub(crate) well_supported: bool,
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

    /// The sample at `idx` of the chunk when it is gathered; `None` when it is not.
    ///
    /// A pair that agrees on where the frame has data — the invariant
    /// [`FrameQuality`] documents — gives every gathered sample a positive confidence.
    #[inline]
    pub(crate) fn sample(&self, idx: usize) -> Option<GateSample> {
        let whole = |confidence| GateSample {
            confidence,
            weight: 1.0,
            well_supported: true,
        };
        match self {
            Self::Everywhere => Some(whole(1.0)),
            Self::Planes {
                coverage,
                confidence,
            } => {
                let coverage = PixelCoverage::new(coverage[idx]);
                coverage.contributes().then(|| GateSample {
                    well_supported: coverage.well_supported(),
                    ..whole(confidence[idx])
                })
            }
            Self::Mask { flags, excluded } => {
                (!QualityFlags::from_byte(flags[idx]).intersects(*excluded)).then(|| whole(1.0))
            }
            Self::Drizzled { weight, confidence } => (weight[idx] > 0.0).then(|| GateSample {
                confidence: confidence[idx],
                weight: weight[idx],
                well_supported: true,
            }),
        }
    }

    pub(crate) const fn everywhere(&self) -> bool {
        matches!(self, Self::Everywhere)
    }
}
