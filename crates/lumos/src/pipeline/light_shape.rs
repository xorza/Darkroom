//! [`LightShape`]: what a run of lights holds, and the stages it is planned over.

use arrayvec::ArrayVec;
use common::USize2;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::frame_read::slots::Slots;
use crate::combine::planned_combine::{PlannedCombine, PlannedFrames};
use crate::drizzle::checked_drizzle::CheckedDrizzle;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::planned_drizzle::PlannedDrizzle;
use crate::frame::frame_info::FrameInfo;
use crate::frame_store::run_shape::RunShape;
use crate::frame_store::run_storage::RunWrites;
use crate::frame_store::stored_layout::StoredLayout;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::error::FrameDescError;
use crate::memory::memory_footprint::MemoryFootprint;
use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
use crate::memory::run_plan::MAX_STAGES;
use crate::registration::resample::WarpScratch;
use crate::registration::resample::warp_extent::WarpSizes;
use crate::star_detection::resources::DetectionResources;

/// What a run of lights holds: how many there are, each one's demosaiced size, the size of
/// the master they are warped onto and whether the reference is warped too, a light's way from its
/// file or the caller to detected, and what the caller held of it before the run read the machine;
/// what the plan's read of a light left for its preparation, held until taken; the source gains the
/// lights share, held from their decode to the end of the run; the bytes their decodes add to the
/// decode cache; whether what a light is drizzled from lies outside the run's memory and scratch
/// already, with the caller or in planes on the disk; and the mosaic they are demosaiced from, with
/// the drizzle after their combine, for a run that has them.
#[derive(Debug)]
pub(super) struct LightShape {
    pub(super) count: usize,
    pub(super) desc: PlanarDesc,
    pub(super) master: USize2,
    pub(super) warps_reference: bool,
    pub(super) prepared: MemoryFootprint,
    pub(super) held_bytes: usize,
    pub(super) peeked_bytes: usize,
    pub(super) gains_bytes: usize,
    pub(super) kept_write_bytes: u64,
    pub(super) stored_sources: bool,
    pub(super) mosaic: Option<Mosaic>,
    pub(super) drizzle: Option<PlannedDrizzle>,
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
            stored_sources: true,
            ..decoded
        }
    }

    /// `count` linear lights decoded one at a time, as `peek` reads them on `workers`: a light's
    /// way is its decode and its statistics.
    pub(super) fn decoded(peek: FrameInfo, count: usize, workers: usize) -> Self {
        Self {
            count,
            desc: peek.desc,
            master: peek.desc.size(),
            warps_reference: false,
            prepared: peek.footprint(workers),
            held_bytes: 0,
            peeked_bytes: 0,
            gains_bytes: 0,
            kept_write_bytes: 0,
            stored_sources: false,
            mosaic: None,
            drizzle: None,
        }
    }

    /// Whether the lights lie with the caller, whatever the tier.
    pub(super) const fn caller_holds(&self) -> bool {
        self.held_bytes > 0
    }

    /// The lights warped onto a master of `master`, the reference among them where
    /// `warps_reference`.
    pub(super) const fn on_master(self, master: USize2, warps_reference: bool) -> Self {
        Self {
            master,
            warps_reference,
            ..self
        }
    }

    /// The lights as detected and waiting for their warp onto a master of `master`: decoded, so no
    /// decode is held or written any more, and on the disk where they were `spilled`.
    pub(super) const fn detected(self, master: USize2, spilled: bool) -> Self {
        Self {
            master,
            peeked_bytes: 0,
            kept_write_bytes: 0,
            stored_sources: spilled || self.caller_holds(),
            ..self
        }
    }

    /// The lights as the master takes them.
    fn registered(&self) -> PlanarDesc {
        PlanarDesc::new(self.master, self.desc.layout())
    }

    /// The lights with `drizzle` after their combine, for a run asked for one.
    ///
    /// # Errors
    ///
    /// Its output is larger than any image.
    pub(super) fn drizzled(
        self,
        drizzle: Option<&CheckedDrizzle<'_>>,
    ) -> Result<Self, FrameDescError> {
        let drizzle = drizzle
            .map(|drizzle| match self.mosaic {
                Some(mosaic) => drizzle.planned(
                    PlanarDesc::new(self.desc.size(), ChannelLayout::Mono),
                    self.master,
                    Deposit::Mosaic(mosaic),
                    self.count,
                ),
                None => drizzle.planned(
                    self.desc,
                    self.master,
                    Deposit::Channels(self.desc.layout()),
                    self.count,
                ),
            })
            .transpose()?;
        Ok(Self { drizzle, ..self })
    }

    /// The bytes a warped light keeps: its channels, two quality planes, flags and gain grid.
    fn warped(&self) -> usize {
        let registered = self.registered();
        StoredLayout::warped(registered).heap_bytes(registered)
    }

    /// What each light keeps for its drizzle: the mosaic it was demosaiced from, or itself.
    fn source_bytes(&self) -> usize {
        self.drizzle
            .as_ref()
            .map_or(0, PlannedDrizzle::source_bytes)
    }

    /// [`Self::source_bytes`] of a light that is one itself, in hand as it is warped.
    fn own_source_bytes(&self) -> usize {
        match self.mosaic {
            Some(_) => 0,
            None => self.source_bytes(),
        }
    }

    /// What the lights write to the decode cache and, at the most, to a spill: each light there as
    /// it is warped, no smaller than as parked, and beside it what it is drizzled from. Where that
    /// is stored already, it is the reference's alone, and only for one stacked unwarped, whose
    /// planes the combine takes.
    fn writes(&self) -> RunWrites {
        let source = self.source_bytes();
        let (each, reference) = if !self.stored_sources {
            (source, 0)
        } else if self.warps_reference || self.mosaic.is_some() {
            (0, 0)
        } else {
            (0, source)
        };
        RunWrites {
            kept_bytes: self.kept_write_bytes,
            spilled_frame_bytes: (self.warped() + each) as u64,
            spilled_beside_bytes: reference as u64,
        }
    }

    /// The run of these lights through `stages`, with the source gains they hold beside the
    /// combine.
    pub(super) fn run_shape(&self, stages: ArrayVec<MemoryStage, MAX_STAGES>) -> RunShape {
        RunShape {
            frame_count: self.count,
            before_bytes: 0,
            stages,
            writes: self.writes(),
            beside_bytes: self.gains_bytes,
        }
    }

    /// The run of these lights from their warp on, detected already and `waiting` of them in
    /// memory.
    pub(super) fn warped_run_shape(
        &self,
        waiting: usize,
        combine: PlannedCombine,
        workers: usize,
    ) -> RunShape {
        let mut stages = self.found_reference(combine, workers);
        let prepared = stages.remove(Self::PREPARE);
        RunShape {
            before_bytes: (prepared.kept_bytes as u64).saturating_mul(waiting as u64),
            ..self.run_shape(stages)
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
        let sizes = WarpSizes {
            source: self.desc.size(),
            output: self.master,
        };
        WarpScratch::heap_bytes(sizes, workers)
    }

    /// What the reference holds in memory while the lights are fitted to it. The resident tier
    /// keeps it so anyway, as one of the lights, and the plan counts it twice there.
    fn reference_bytes(&self) -> usize {
        if self.warps_reference {
            self.warped()
        } else {
            self.prepared.kept - self.held_bytes
        }
    }

    /// The stages of the lights with the reference found, combined as `combine` on `workers`: each
    /// light prepared and detected; then warped and fitted, the light it warps from, the warp's
    /// planes and the fit's buffers in hand, beside the reference; the combine; the drizzle.
    pub(super) fn found_reference(
        &self,
        combine: PlannedCombine,
        workers: usize,
    ) -> ArrayVec<MemoryStage, MAX_STAGES> {
        // A warped light smaller than the caller's own takes nothing beyond what the caller holds.
        let warped = (self.warped() + self.source_bytes()).saturating_sub(self.held_bytes);
        let mosaic = self.source_bytes() - self.own_source_bytes();
        let frames = self.warped_frames(workers);
        [
            MemoryStage {
                kept_bytes: self.prepared.kept + mosaic - self.held_bytes,
                held_bytes: self.peeked_bytes + self.gains_bytes,
                in_flight_bytes: self.prepared.transient() + self.detector_bytes(workers),
                units: Units::Frames,
                set: FrameSet::Stored,
            },
            MemoryStage {
                kept_bytes: warped,
                held_bytes: self.gains_bytes + self.reference_bytes(),
                in_flight_bytes: self.prepared.kept - self.own_source_bytes()
                    + self.warp_bytes(workers)
                    + combine.pair_bytes(&frames),
                units: Units::Frames,
                set: FrameSet::Stored,
            },
            self.combined(&frames, combine),
        ]
        .into_iter()
        .chain(self.drizzle_stage(workers))
        .collect()
    }

    /// The stages of the lights with the reference named, combined as `combine` on `workers`: each
    /// light taken through its preparation, its detection, its warp and its fit by one worker,
    /// which keeps only the warped light, and holds its detector, its warp's planes and its fit's
    /// buffers from one light to the next, beside the reference; the combine; the drizzle.
    pub(super) fn named_reference(
        &self,
        combine: PlannedCombine,
        workers: usize,
    ) -> ArrayVec<MemoryStage, MAX_STAGES> {
        debug_assert_eq!(self.held_bytes, 0, "a single pass decodes its own lights");
        let warped = self.warped() + self.source_bytes();
        let frames = self.warped_frames(workers);
        [
            MemoryStage {
                kept_bytes: warped,
                held_bytes: self.peeked_bytes + self.gains_bytes + self.reference_bytes(),
                in_flight_bytes: self.prepared.peak - self.own_source_bytes()
                    + self.detector_bytes(workers)
                    + self.warp_bytes(workers)
                    + combine.pair_bytes(&frames),
                units: Units::Frames,
                set: FrameSet::Stored,
            },
            self.combined(&frames, combine),
        ]
        .into_iter()
        .chain(self.drizzle_stage(workers))
        .collect()
    }

    /// The drizzle of a run that has one, beside the source gains.
    fn drizzle_stage(&self, workers: usize) -> Option<MemoryStage> {
        let drizzle = self.drizzle.as_ref()?;
        let stage = drizzle.stage(self.source_bytes() - self.held_bytes, workers);
        Some(MemoryStage {
            held_bytes: stage.held_bytes + self.gains_bytes,
            ..stage
        })
    }

    /// The warped lights as the combine reads them on `workers`: each covers only the pixels its
    /// warp reached.
    fn warped_frames(&self, workers: usize) -> PlannedFrames {
        let desc = self.registered();
        PlannedFrames {
            count: self.count,
            desc,
            layout: StoredLayout::warped(desc),
            slots: Slots::new(None, desc.channel_count()),
            workers,
        }
    }

    /// The combine of the warped lights `frames`, which leaves what each is drizzled from, beside
    /// the source gains.
    fn combined(&self, frames: &PlannedFrames, combine: PlannedCombine) -> MemoryStage {
        let sources = self.source_bytes().saturating_sub(self.held_bytes);
        let stage = combine.combine_stage(frames, sources);
        MemoryStage {
            held_bytes: stage.held_bytes + self.gains_bytes,
            ..stage
        }
    }
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::combine::frame_read::slots::Slots;
    use crate::combine::normalization::Normalization;
    use crate::combine::normalization::planned_pair::PlannedPair;
    use crate::combine::planned_combine::PlannedCombine;
    use crate::combine::stack_config::StackConfig;
    use crate::drizzle::checked_drizzle::CheckedDrizzle;
    use crate::drizzle::drizzle_config::DrizzleConfig;
    use crate::frame::frame_info::{DecoderBytes, FrameInfo};
    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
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
        let stage = |kept, held, in_flight, units| MemoryStage {
            kept_bytes: kept,
            held_bytes: held,
            in_flight_bytes: in_flight,
            units,
            set: match units {
                Units::Frames => FrameSet::Stored,
                _ => FrameSet::Read,
            },
        };
        let tail = || stage(0, 80 + 1301, 312, Units::Rows(4));
        let decoded = LightShape::decoded(peek, 3, 1);
        assert_eq!(
            decoded.found_reference(planned, 1)[..],
            [
                stage(80, 0, 264_920, Units::Frames),
                stage(224, 80, 144, Units::Frames),
                tail(),
            ]
        );
        assert_eq!(
            decoded.named_reference(planned, 1)[..],
            [stage(224, 80, 265_064, Units::Frames), tail()]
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
        let beside = |stage: MemoryStage| MemoryStage {
            held_bytes: stage.held_bytes + 16,
            ..stage
        };
        assert_eq!(
            gained.found_reference(planned, 1)[..],
            [
                stage(80, 16, 264_920, Units::Frames),
                stage(224, 16 + 80, 144, Units::Frames),
                beside(tail()),
            ]
        );
        assert_eq!(
            gained.named_reference(planned, 1)[..],
            [stage(224, 16 + 80, 265_064, Units::Frames), beside(tail()),]
        );
        assert_eq!(
            LightShape::held(peek, 3, 1).found_reference(planned, 1)[..],
            [
                stage(0, 0, 264_920, Units::Frames),
                stage(144, 0, 144, Units::Frames),
                tail(),
            ]
        );
    }

    /// A drizzle keeps what it reads of each light of the test above from its preparation on: a
    /// linear light its own 80 B, which its warp then no longer holds beside what it keeps, and a
    /// mosaic light its mosaic's 80 B beside the light made of it. A light the caller holds is kept
    /// where it lies, so the run adds the whole warped light, 224 B, and its drizzle none of it.
    ///
    /// Spilled, each light writes its warped form, 224 B, and its source, 80 B; the caller's
    /// lights, and those a decode cache keeps, only the reference's, whose own planes the combine
    /// takes.
    #[test]
    fn a_drizzle_keeps_each_light_until_its_turn() {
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
        let config = DrizzleConfig::default();
        let stack = StackConfig::light();
        let drizzle = CheckedDrizzle::checked(&config, &stack, stack.quality).unwrap();
        let decoded = || LightShape::decoded(peek, 3, 1);
        let mosaic = Some(Mosaic::Bayer(BayerPattern::Rggb));
        for (label, shape, found, named, spilled) in [
            (
                "linear",
                decoded(),
                [(80, 264_920), (304, 64), (80, 312), (80, 0)],
                Some([(304, 264_984), (80, 312), (80, 0)]),
                (304, 0),
            ),
            (
                "mosaic",
                LightShape {
                    mosaic,
                    ..decoded()
                },
                [(160, 264_920), (304, 144), (80, 312), (80, 0)],
                Some([(304, 265_064), (80, 312), (80, 0)]),
                (304, 0),
            ),
            (
                "kept",
                LightShape {
                    stored_sources: true,
                    ..decoded()
                },
                [(80, 264_920), (304, 64), (80, 312), (80, 0)],
                Some([(304, 264_984), (80, 312), (80, 0)]),
                (224, 80),
            ),
            (
                "held",
                LightShape::held(peek, 3, 1),
                [(0, 264_920), (224, 64), (0, 312), (0, 0)],
                None,
                (224, 80),
            ),
        ] {
            let shape = LightShape {
                gains_bytes: 16,
                ..shape
            }
            .drizzled(Some(&drizzle))
            .unwrap();
            let kept = |stages: &[MemoryStage]| -> Vec<(usize, usize)> {
                stages
                    .iter()
                    .map(|stage| (stage.kept_bytes, stage.in_flight_bytes))
                    .collect()
            };
            let stages = shape.found_reference(planned, 1);
            assert_eq!(kept(&stages), found, "{label}");
            let last = stages.last().unwrap();
            let own = shape.drizzle.unwrap().stage(0, 1);
            assert_eq!(last.held_bytes, own.held_bytes + 16, "{label}");
            assert_eq!(last.units, own.units, "{label}");
            if let Some(named) = named {
                assert_eq!(kept(&shape.named_reference(planned, 1)), named, "{label}");
            }
            let writes = shape.run_shape(stages).writes;
            assert_eq!(
                (writes.spilled_frame_bytes, writes.spilled_beside_bytes),
                spilled,
                "{label}"
            );
        }
        let plain = decoded().drizzled(None).unwrap();
        let stages = plain.found_reference(planned, 1);
        let writes = plain.run_shape(stages).writes;
        assert_eq!(
            (writes.spilled_frame_bytes, writes.spilled_beside_bytes),
            (224, 0)
        );
    }

    /// The lights of the first test on a master of 6 × 5, the reference warped onto it too: warped
    /// they hold 3 planes of 30 pixels, 360 B, 30 flag bytes and the gain grid, whose nodes lie 4
    /// px apart, 3 × 2 of them, 24 B: 414 B, the reference as much beside them, and a warp its 80 B
    /// source, 16 B of grown flags, 30 B of the warped ones and its worker's 32 B: 158 B. Their
    /// preparation is the same on any master.
    ///
    /// Detected, they hold no file and write none to the cache. Spilled, each writes its warped
    /// form and, where it lay in memory, what it is drizzled from, 80 B; one already on the disk,
    /// or with the caller, writes none, and a warped reference is no copy of its own frame.
    #[test]
    fn a_master_of_another_size_changes_the_warped_lights_alone() {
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
        let master = USize2::new(6, 5);
        let shape = LightShape::decoded(peek, 3, 1).on_master(master, true);
        let stages = shape.found_reference(planned, 1);
        let own = LightShape::decoded(peek, 3, 1).found_reference(planned, 1);
        assert_eq!(stages[0], own[0]);
        assert_eq!(
            stages[1],
            MemoryStage {
                kept_bytes: 414,
                held_bytes: 414,
                in_flight_bytes: 158,
                units: Units::Frames,
                set: FrameSet::Stored,
            }
        );
        assert_eq!(stages[2].kept_bytes, 0);
        assert_eq!(stages[2].units, Units::Rows(5));

        // The caller's lights on a master of 2 × 2, one warped 48 + 4 + 16 = 68 B against its own
        // 80: a warp keeps nothing beyond them, and holds the reference's 68 beside its 80 B
        // source, 16 B of grown flags, 4 B of the warped ones and its worker's 32.
        let small = LightShape::held(peek, 3, 1).on_master(USize2::new(2, 2), true);
        let stages = small.found_reference(planned, 1);
        assert_eq!(
            stages[1],
            MemoryStage {
                kept_bytes: 0,
                held_bytes: 68,
                in_flight_bytes: 132,
                units: Units::Frames,
                set: FrameSet::Stored,
            }
        );
        assert_eq!(stages[2].kept_bytes, 0);
        assert_eq!(stages[2].units, Units::Rows(2));

        let config = DrizzleConfig::default();
        let stack = StackConfig::light();
        let drizzle = CheckedDrizzle::checked(&config, &stack, stack.quality).unwrap();
        let read = LightShape {
            peeked_bytes: 30,
            kept_write_bytes: 40,
            ..LightShape::decoded(peek, 3, 1).on_master((4, 4).into(), true)
        };
        let held = LightShape::held(peek, 3, 1).on_master((4, 4).into(), true);
        for (label, shape, spilled, source_bytes) in [
            ("in memory", read, false, 80),
            ("with the caller", held, false, 0),
            (
                "on the disk",
                LightShape::decoded(peek, 3, 1).on_master(master, true),
                true,
                0,
            ),
        ] {
            let shape = shape
                .detected(master, spilled)
                .drizzled(Some(&drizzle))
                .unwrap();
            for waiting in [0, 2] {
                let run = shape.warped_run_shape(waiting, planned, 1);
                assert_eq!(run.stages[..], shape.found_reference(planned, 1)[1..]);
                // A light in memory waits with its 80 B, one the caller holds with none.
                let waiting_bytes = if shape.caller_holds() { 0 } else { 80 };
                assert_eq!(run.before_bytes, waiting as u64 * waiting_bytes, "{label}");
                assert_eq!(run.writes.kept_bytes, 0, "{label}");
                assert_eq!(
                    run.writes.spilled_frame_bytes,
                    414 + source_bytes,
                    "{label}"
                );
                assert_eq!(run.writes.spilled_beside_bytes, 0, "{label}");
            }
        }
    }
}
