//! [`LightShape`]: what a run of lights holds, and the stages it is planned over.

use imaginarium::PlanarDesc;

use crate::combine::frame_read::slots::Slots;
use crate::combine::planned_combine::{PlannedCombine, PlannedFrames};
use crate::frame::frame_info::FrameInfo;
use crate::frame_store::run_shape::RunShape;
use crate::frame_store::run_storage::RunWrites;
use crate::frame_store::stored_layout::StoredLayout;
use crate::memory::footprint::Footprint;
use crate::memory::stage::{Stage, Units};
use crate::registration::resample::WarpScratch;
use crate::star_detection::resources::DetectionResources;

/// What a run of lights holds: how many there are, each one's demosaiced dimensions, its way from
/// its file or the caller to detected, and what the caller held of it before the run read the
/// machine; what the plan's read of a light left for its preparation, held until taken; the
/// source gains the lights share, held from their decode to the end of the run; and the bytes
/// their decodes add to the decode cache.
#[derive(Debug)]
pub(super) struct LightShape {
    pub(super) count: usize,
    pub(super) desc: PlanarDesc,
    pub(super) prepared: Footprint,
    pub(super) held_bytes: usize,
    pub(super) peeked_bytes: usize,
    pub(super) gains_bytes: usize,
    pub(super) kept_write_bytes: u64,
}

impl LightShape {
    pub(super) const PREPARE: usize = 0;
    pub(super) const WARP: usize = 1;
    pub(super) const PASS: usize = 0;

    /// [`Self::decoded`], but for lights the caller holds, which the plan charges only what the run
    /// adds to them.
    pub(super) fn held(peek: FrameInfo, count: usize, workers: usize) -> Self {
        let decoded = Self::decoded(peek, count, workers);
        Self {
            held_bytes: decoded.prepared.kept,
            ..decoded
        }
    }

    /// `count` linear lights decoded one at a time, as `peek` reads them on `workers`: a light's
    /// way is its decode and its statistics.
    pub(super) fn decoded(peek: FrameInfo, count: usize, workers: usize) -> Self {
        Self {
            count,
            desc: peek.desc,
            prepared: peek.footprint(workers),
            held_bytes: 0,
            peeked_bytes: 0,
            gains_bytes: 0,
            kept_write_bytes: 0,
        }
    }

    /// The bytes a warped light keeps: its channels, two quality planes, flags and gain grid.
    const fn warped(&self) -> usize {
        StoredLayout::warped(self.desc).heap_bytes(self.desc)
    }

    /// The most the lights write to a spill: each as it is warped, no smaller than as parked.
    const fn spill_bytes(&self) -> u64 {
        (self.warped() as u64).saturating_mul(self.count as u64)
    }

    /// The run of these lights through `stages`: what they write to the decode cache and the
    /// spill, and the source gains they hold beside the combine.
    pub(super) const fn run_shape<const N: usize>(&self, stages: [Stage; N]) -> RunShape<N> {
        RunShape {
            frame_count: self.count,
            stages,
            writes: RunWrites {
                kept_bytes: self.kept_write_bytes,
                spilled_bytes: self.spill_bytes(),
            },
            beside_bytes: self.gains_bytes,
        }
    }

    /// What each worker's detector holds throughout, its filters' bands on `workers`: its pool of
    /// image-sized planes.
    fn detector_bytes(&self, workers: usize) -> usize {
        DetectionResources::heap_bytes(self.desc.size(), workers)
    }

    /// What each light's warp on `workers` holds beside its source and its result: a flagged
    /// light's planes.
    const fn warp_bytes(&self, workers: usize) -> usize {
        WarpScratch::heap_bytes(self.desc.size(), workers)
    }

    /// What the reference holds in memory while the lights are fitted to it. The resident tier
    /// keeps it so anyway, as one of the lights, and the plan counts it twice there.
    const fn reference_bytes(&self) -> usize {
        self.prepared.kept - self.held_bytes
    }

    /// The stages of the lights with the reference found, combined as `combine` on `workers`: each
    /// light prepared and detected; then warped and fitted, the light it warps from, the warp's
    /// planes and the fit's buffers in hand, beside the reference; the combine.
    pub(super) fn found_reference(&self, combine: PlannedCombine, workers: usize) -> [Stage; 3] {
        let warped = self.warped() - self.held_bytes;
        let frames = self.warped_frames(workers);
        [
            Stage {
                kept_bytes: self.prepared.kept - self.held_bytes,
                held_bytes: self.peeked_bytes + self.gains_bytes,
                in_flight_bytes: self.prepared.transient() + self.detector_bytes(workers),
                units: Units::Frames,
            },
            Stage {
                kept_bytes: warped,
                held_bytes: self.gains_bytes + self.reference_bytes(),
                in_flight_bytes: self.prepared.kept
                    + self.warp_bytes(workers)
                    + combine.pair_bytes(&frames),
                units: Units::Frames,
            },
            self.combined(&frames, warped, combine),
        ]
    }

    /// The stages of the lights with the reference named, combined as `combine` on `workers`: each
    /// light taken through its preparation, its detection, its warp and its fit by one worker,
    /// which keeps only the warped light, and holds its detector, its warp's planes and its fit's
    /// buffers from one light to the next, beside the reference; the combine.
    pub(super) fn named_reference(&self, combine: PlannedCombine, workers: usize) -> [Stage; 2] {
        debug_assert_eq!(self.held_bytes, 0, "a single pass decodes its own lights");
        let warped = self.warped();
        let frames = self.warped_frames(workers);
        [
            Stage {
                kept_bytes: warped,
                held_bytes: self.peeked_bytes + self.gains_bytes + self.reference_bytes(),
                in_flight_bytes: self.prepared.peak
                    + self.detector_bytes(workers)
                    + self.warp_bytes(workers)
                    + combine.pair_bytes(&frames),
                units: Units::Frames,
            },
            self.combined(&frames, warped, combine),
        ]
    }

    /// The warped lights as the combine reads them on `workers`: each covers only the pixels its
    /// warp reached.
    fn warped_frames(&self, workers: usize) -> PlannedFrames {
        let desc = self.desc;
        PlannedFrames {
            count: self.count,
            desc,
            layout: StoredLayout::warped(desc),
            slots: Slots::new(None, desc.channel_count()),
            coverage_planes: 1,
            workers,
        }
    }

    /// The combine of the warped lights `frames`, each kept at `kept`, beside the source gains.
    fn combined(&self, frames: &PlannedFrames, kept: usize, combine: PlannedCombine) -> Stage {
        let stage = combine.combine_stage(frames, kept);
        Stage {
            held_bytes: stage.held_bytes + self.gains_bytes,
            ..stage
        }
    }
}

#[cfg(test)]
mod tests {
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::combine::frame_read::slots::Slots;
    use crate::combine::normalization::Normalization;
    use crate::combine::normalization::planned_pair::PlannedPair;
    use crate::combine::planned_combine::PlannedCombine;
    use crate::frame::frame_info::{DecoderBytes, FrameInfo};
    use crate::memory::stage::{Stage, Units};
    use crate::pipeline::light_shape::LightShape;
    use crate::stack_product::quality_planes::QualityPlanes;

    /// Three mono lights of 4 × 4 with no normalization and the image alone, on one worker.
    ///
    /// A light decodes to 16 pixels of 4 bytes and 16 flag bytes, 80 B, and its statistics hold a
    /// histogram of 65 536 counts of 4 bytes and a row of 16 B, 262 160 B, more than MRS over its
    /// 16 pixels. Its detector holds 3 planes, 192 B, 4 bitmasks of 4 rows padded to 128 bits, 256
    /// B, 2 surfaces of one tile, its value and second derivative, 2 centres and a reader's 3 + 4
    /// samples, 44 B each, its worker's band of the widest filter, 57 rows of 4 samples, 912 B, and
    /// the deblend sets of its worker and of the threads outside the pool, room for the frame's 16
    /// pixels at 41 B each, 1312 B: 2760 B. Warped it holds 3 planes, 192 B, its flags and a 2 × 2
    /// gain grid, 16 B each: 224 B, and a row copies 12 + 1 B a pixel of three over 4 pixels into
    /// each of two chunk copies, 312 B; the gain is read where it lies. The combine holds the image
    /// and its flag byte, 80 B, and its one worker a combine scratch for three frames, 1301 B (see
    /// the loader's test). A warp's flag planes are the grown flags and the warped flags', a
    /// byte a pixel each, 32 B, and its worker's block ORs of the growth, two of a strip of the 4
    /// columns down the 4 rows, 32 B: 64 B.
    ///
    /// Found, a light in work holds its statistics and its detector, 264 920 B, and a warp its 80 B
    /// source and its planes, 144 B, beside the reference as it decoded, 80 B, but for lights the
    /// caller holds. With no normalization a fit holds nothing; with one it holds what the pair of
    /// frames asks ([`PlannedPair`]). The source gains the lights share stay beside every stage.
    /// Named, a worker holds the light at its peak, 262 240 B, the detector and the warp's planes,
    /// 265 064 B. Held by the caller, a light keeps nothing until it is warped, then
    /// 224 − 80 = 144 B.
    #[test]
    fn a_light_is_kept_as_each_stage_leaves_it() {
        let peek = FrameInfo {
            desc: PlanarDesc::new((4, 4), ChannelLayout::Mono),
            cfa_type: None,
            decoder: DecoderBytes::default(),
            gain_bytes: 0,
        };
        let planned = PlannedCombine {
            normalization: Normalization::None,
            quality: QualityPlanes::IMAGE_ONLY,
            structure: false,
            trails: false,
        };
        let stage = |kept, held, in_flight, units| Stage {
            kept_bytes: kept,
            held_bytes: held,
            in_flight_bytes: in_flight,
            units,
        };
        let tail = |kept| stage(kept, 80 + 1301, 312, Units::Rows(4));
        let decoded = LightShape::decoded(peek, 3, 1);
        assert_eq!(
            decoded.found_reference(planned, 1),
            [
                stage(80, 0, 264_920, Units::Frames),
                stage(224, 80, 144, Units::Frames),
                tail(224),
            ]
        );
        assert_eq!(
            decoded.named_reference(planned, 1),
            [stage(224, 80, 265_064, Units::Frames), tail(224)]
        );
        // A fit's buffers are a warp's in the first schedule, a worker's in the other.
        let fitted = PlannedCombine {
            normalization: Normalization::Global,
            ..planned
        };
        let pair = PlannedPair {
            desc: peek.desc,
            slots: Slots::new(None, 1),
            normalization: Normalization::Global,
        }
        .heap_bytes();
        assert_eq!(
            decoded.found_reference(fitted, 1)[1],
            stage(224, 80, 144 + pair, Units::Frames)
        );
        assert_eq!(
            decoded.named_reference(fitted, 1)[0],
            stage(224, 80, 265_064 + pair, Units::Frames)
        );
        // A file the plan's read left for a light's preparation stays beside the preparing,
        // until the light is taken: on each route's first stage.
        let peeked = LightShape {
            peeked_bytes: 30,
            ..LightShape::decoded(peek, 3, 1)
        };
        assert_eq!(
            peeked.found_reference(planned, 1)[0],
            stage(80, 30, 264_920, Units::Frames)
        );
        assert_eq!(
            peeked.named_reference(planned, 1)[0],
            stage(224, 30 + 80, 265_064, Units::Frames)
        );
        // The source gains the lights share, 16 B, stay beside every stage of either route.
        let gained = LightShape {
            gains_bytes: 16,
            ..LightShape::decoded(peek, 3, 1)
        };
        let beside = |stage: Stage| Stage {
            held_bytes: stage.held_bytes + 16,
            ..stage
        };
        assert_eq!(
            gained.found_reference(planned, 1),
            [
                stage(80, 16, 264_920, Units::Frames),
                stage(224, 16 + 80, 144, Units::Frames),
                beside(tail(224)),
            ]
        );
        assert_eq!(
            gained.named_reference(planned, 1),
            [
                stage(224, 16 + 80, 265_064, Units::Frames),
                beside(tail(224)),
            ]
        );
        assert_eq!(
            LightShape::held(peek, 3, 1).found_reference(planned, 1),
            [
                stage(0, 0, 264_920, Units::Frames),
                stage(144, 0, 144, Units::Frames),
                tail(144),
            ]
        );
    }
}
