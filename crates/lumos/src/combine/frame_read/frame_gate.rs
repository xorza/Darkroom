//! [`FrameGate`]: where the combine gathers one frame's samples over a chunk, and at what
//! confidence.

use common::{USize2, USizeRect2};
use glam::USizeVec2;

use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::pixel_group::PixelGroup;
use crate::combine::pixel_coverage::PixelCoverage;
use crate::combine::sample_lanes::{LANES, Lanes};
use crate::frame::frame_quality::FrameQuality;
use crate::image::flags::quality_flags::QualityFlags;

/// One frame's quality over a chunk of pixels: whether its sample at each is gathered, and
/// the confidence that divides the sample's noise there.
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
}

/// One frame at the pixels of a [`PixelGroup`]. Where it is not gathered, the figures beside
/// `there` say nothing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GateLanes {
    pub(crate) there: [bool; LANES],
    pub(crate) confidences: Lanes,
    /// [`PixelCoverage::well_supported`]; a frame that is not interpolated always is.
    pub(crate) well_supported: [bool; LANES],
}

impl<'a> FrameGate<'a> {
    /// A frame's gate over `chunk`.
    pub(crate) const fn of_chunk(chunk: &FrameChunk<'a>) -> Self {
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
        }
    }

    /// The box of the pixels gathered of a frame of `size`, which the gate is over whole; empty for
    /// a frame of none. A row is read from either end up to its first.
    pub(crate) fn bounds(&self, size: USize2) -> USizeRect2 {
        if self.everywhere() {
            return USizeRect2::new(USizeVec2::ZERO, USizeVec2::new(size.width, size.height));
        }
        let mut bounds = USizeRect2::empty();
        for y in 0..size.height {
            let there = |x: &usize| self.contributes(y * size.width + x);
            if let Some(first) = (0..size.width).find(there) {
                let last = (first..size.width)
                    .rfind(there)
                    .expect("the row holds a pixel gathered");
                bounds.include(USizeVec2::new(first, y));
                bounds.include(USizeVec2::new(last, y));
            }
        }
        bounds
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
                }
            }
            Self::Mask { flags, excluded } => GateLanes {
                there: group
                    .read(flags)
                    .map(|byte| !QualityFlags::from_byte(byte).intersects(*excluded)),
                ..WHOLE
            },
        }
    }

    pub(crate) const fn everywhere(&self) -> bool {
        matches!(self, Self::Everywhere)
    }
}

#[cfg(test)]
mod test_internals {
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

#[cfg(test)]
mod tests {
    use common::{USize2, USizeRect2};
    use glam::USizeVec2;

    use crate::combine::frame_read::frame_gate::FrameGate;
    use crate::image::flags::quality_flags::QualityFlags;

    /// The box is of every row's outermost pixels gathered: (2, 1) and (4, 1), (1, 2), of 6 × 4,
    /// by either gate that reads a plane. None gathered leaves none, and a frame without quality
    /// is there whole.
    #[test]
    fn the_bounds_hold_every_pixel_gathered() {
        let size = USize2::new(6, 4);
        let there = [(2, 1), (4, 1), (1, 2)].map(|(x, y)| y * 6 + x);
        let rect = |min, max| USizeRect2::new(USizeVec2::from(min), USizeVec2::from(max));
        let coverage: Vec<f32> = (0..24)
            .map(|idx| f32::from(u8::from(there.contains(&idx))))
            .collect();
        let flags: Vec<u8> = (0..24)
            .map(|idx| {
                if there.contains(&idx) {
                    0
                } else {
                    QualityFlags::NO_DATA.byte()
                }
            })
            .collect();
        let excluded = QualityFlags::NO_DATA;
        for gate in [
            FrameGate::Planes {
                coverage: &coverage,
                confidence: &coverage,
            },
            FrameGate::Mask {
                flags: &flags,
                excluded,
            },
        ] {
            assert_eq!(gate.bounds(size), rect((1, 1), (5, 3)), "{gate:?}");
        }
        let nowhere = FrameGate::Planes {
            coverage: &[0.0; 24],
            confidence: &[0.0; 24],
        };
        assert_eq!(nowhere.bounds(size).area(), 0);
        assert_eq!(FrameGate::Everywhere.bounds(size), rect((0, 0), (6, 4)));
    }
}
