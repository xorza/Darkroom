//! [`DrizzleShape`]: what a drizzle run holds, and the tier its frames live in.

use crate::combine::frame_read::slots::Slots;
use crate::combine::planned_combine::{PlannedCombine, PlannedFrames};
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::drizzle::planned_drizzle::PlannedDrizzle;
use crate::frame::frame_info::{DecoderBytes, FrameInfo};
use crate::frame::frame_stats::FrameStats;
use crate::frame_store::run_shape::RunShape;
use crate::frame_store::run_storage::RunWrites;
use crate::frame_store::stored_layout::StoredLayout;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::ingest::file_set::FilesPeek;
use crate::memory::memory_footprint::MemoryFootprint;
use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
use crate::registration::resample::WarpScratch;
use crate::registration::resample::warp_extent::WarpSizes;

/// What a drizzle run of `frame_count` frames holds, which decides the tier it keeps them in: each
/// frame warped for the registered stack, and beside it as it came, for its drizzle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DrizzleShape {
    pub(crate) drizzle: PlannedDrizzle,
    pub(crate) frame_count: usize,
    /// What the plan read off a set of files, each decoded when its turn comes; `None` for frames
    /// handed over decoded, the caller's until their own drizzle.
    pub(crate) files: Option<FilesPeek>,
    /// Whether a decode cache holds the files' frames, so a tier that spills writes none of them.
    pub(crate) keeps_sources: bool,
    /// How an X-Trans mosaic demosaics for the stack.
    pub(crate) passes: MarkesteijnPasses,
}

impl DrizzleShape {
    /// The run of this shape stacked as `combine`, on `workers`: what it writes to disk (the
    /// decoded frames the decode cache does not hold yet, and the warped ones and their sources
    /// when they spill) and what it holds beside its combine.
    pub(crate) fn run_shape(&self, combine: PlannedCombine, workers: usize) -> RunShape {
        let parked = if self.keeps_sources {
            0
        } else {
            self.source_bytes()
        };
        RunShape {
            frame_count: self.frame_count,
            before_bytes: 0,
            stages: self.stages(combine, workers).into(),
            writes: RunWrites {
                kept_bytes: self.files.map_or(0, |peek| peek.kept_write_bytes()),
                spilled_frame_bytes: (self.warped_bytes() + parked) as u64,
                spilled_beside_bytes: 0,
            },
            beside_bytes: self.gains_bytes(),
        }
    }

    fn warped_bytes(&self) -> usize {
        let linear = self.drizzle.linear();
        StoredLayout::warped(linear).heap_bytes(linear)
    }

    /// What the run holds of a frame's source until its drizzle, beyond what the caller holds.
    fn source_bytes(&self) -> usize {
        self.files.map_or(0, |_| self.drizzle.source_bytes())
    }

    /// The source gains frames decoded from files share, held through every stage; the caller
    /// holds those of frames it handed over.
    fn gains_bytes(&self) -> usize {
        self.files.map_or(0, |peek| peek.gains_bytes)
    }

    /// One frame's way to its warp on `workers`, its source staying beside it: decoded, made
    /// linear, measured, warped.
    fn way(&self, workers: usize) -> MemoryFootprint {
        let DrizzleGeometry { input, deposit, .. } = self.drizzle.geometry;
        let linear = self.drizzle.linear();
        let warped = self.warped_bytes();
        let source = self.source_bytes();
        let sizes = WarpSizes {
            source: input.size(),
            output: linear.size(),
        };
        let info = FrameInfo {
            desc: input,
            cfa_type: deposit.mosaic().map(CfaType::Mosaic),
            decoder: self
                .files
                .map_or_else(DecoderBytes::default, |peek| peek.info.decoder),
            gain_bytes: 0,
        };
        // A frame that is linear already is measured and warped from where its source lies.
        let made = match deposit.mosaic() {
            Some(_) => info.demosaiced(
                MemoryFootprint::kept(self.drizzle.source_bytes()),
                self.passes,
                workers,
            ),
            None => MemoryFootprint::kept(0),
        };
        let worked = made
            .beside(FrameStats::heap_bytes(linear, None, workers))
            .then(MemoryFootprint {
                kept: warped,
                peak: made.kept + warped + WarpScratch::heap_bytes(sizes, workers),
            });
        let decoded = match self.files {
            Some(_) => info.decoded(),
            None => MemoryFootprint::kept(0),
        };
        decoded.then(MemoryFootprint {
            kept: worked.kept + source,
            peak: worked.peak + source,
        })
    }

    /// The stages of a run of this shape stacked as `combine` on `workers`: each frame warped, one
    /// at a time, beside what the plan's read of a file holds until that frame's decode takes it;
    /// the normalization; the combine, which leaves the sources; the drizzle, a source at a time.
    fn stages(&self, combine: PlannedCombine, workers: usize) -> [MemoryStage; 4] {
        let linear = self.drizzle.linear();
        let source = self.source_bytes();
        let gains = self.gains_bytes();
        let way = self.way(workers);
        let [normalize, combine] = combine.stages(
            PlannedFrames {
                count: self.frame_count,
                desc: linear,
                layout: StoredLayout::warped(linear),
                slots: Slots::new(None, linear.channel_count()),
                workers,
            },
            way.kept,
        );
        [
            MemoryStage {
                kept_bytes: way.kept,
                held_bytes: self.files.map_or(0, |peek| peek.held_bytes),
                in_flight_bytes: way.transient(),
                units: Units::Serial,
                set: FrameSet::Stored,
            },
            normalize,
            MemoryStage {
                kept_bytes: source,
                ..combine
            },
            self.drizzle.stage(source, workers),
        ]
        .map(|stage| MemoryStage {
            held_bytes: stage.held_bytes + gains,
            ..stage
        })
    }
}

#[cfg(test)]
mod tests {
    use imaginarium::{ChannelLayout, PlanarDesc};

    use crate::combine::normalization::Normalization;
    use crate::combine::planned_combine::PlannedCombine;
    use crate::drizzle::deposit::Deposit;
    use crate::drizzle::drizzle_geometry::DrizzleGeometry;
    use crate::drizzle::drizzle_sampling::{DrizzleSampling, DrizzleScale};
    use crate::drizzle::drizzle_shape::DrizzleShape;
    use crate::drizzle::planned_drizzle::PlannedDrizzle;
    use crate::frame::frame_info::{DecoderBytes, FrameInfo};
    use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
    use crate::ingest::file_set::FilesPeek;
    use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
    use crate::stack_product::quality_planes::QualityPlanes;

    /// Three mono frames of 2 × 2 drizzled by points onto 4 × 4, with no normalization and the image
    /// alone, on one worker.
    ///
    /// A frame decodes to 4 pixels of 4 bytes and 4 flag bytes, 20 B, and stays beside its warped
    /// form: 3 planes of 16 B, 4 flag bytes and a gain grid of 2 × 2 nodes of 4 B, 68 B. Its
    /// statistics hold a histogram of 65 536 counts of 4 bytes and a row of 8 B, 262 152 B, beside
    /// the 20: the way peaks at 262 172 B, 262 084 past the 88 kept. The combine holds the image and
    /// its flag byte, 20 B, and its one worker a scratch for three frames, 1301 B (see the loader's
    /// test); a row copies three frames of 13 B a pixel over 2 pixels into each of two chunk copies,
    /// 156 B. It leaves the sources.
    ///
    /// The drizzle holds that stack, 20 B; the sums of 16 pixels, a flux, a weight and a flag byte
    /// each, 144 B; and what a mask is made in: 3 bit planes of 2 rows padded to 16 B, 96 B; the
    /// stack's grown flags, 4 B, and two block ORs of a strip of 2 columns down 2 rows, 8 B; and its
    /// worker's 34 rows of 2 pixels, 3 floats, a flag byte and a position each, 29 B a pixel,
    /// 1972 B. 2244 in all.
    ///
    /// A peek that holds 8 B for its frame's decode charges them to the first stage alone; the
    /// source gains the frames share, 16 B, stay beside every stage. The decode cache is written its
    /// two uncached frames whole, 20 B each with the 16 B of their 4 samples again and their 16 B
    /// gain, 104 B; and where it keeps them, a
    /// spill writes the warped frames alone.
    #[test]
    fn each_stage_holds_what_its_work_does() {
        let combine = PlannedCombine {
            normalization: Normalization::None,
            quality: QualityPlanes::IMAGE_ONLY,
            structure: false,
            trails: false,
        };
        let input = PlanarDesc::new((2, 2), ChannelLayout::Mono);
        let peek = |decoder, gains_bytes, held_bytes| FilesPeek {
            idx: 0,
            info: FrameInfo {
                desc: input,
                cfa_type: None,
                decoder,
                gain_bytes: 16,
            },
            uncached_count: 2,
            held_bytes,
            gains_bytes,
        };
        let geometry = DrizzleGeometry::checked(
            input,
            input.size(),
            Deposit::Channels(ChannelLayout::Mono),
            DrizzleSampling::Point {
                scale: DrizzleScale::new(2.0),
            },
        )
        .unwrap();
        let shape = |files, keeps_sources| DrizzleShape {
            drizzle: PlannedDrizzle {
                geometry,
                planes: QualityPlanes::IMAGE_ONLY,
                stacked: QualityPlanes::IMAGE_ONLY,
                scatter: false,
                trail_frames: 0,
            },
            frame_count: 3,
            files,
            keeps_sources,
            passes: MarkesteijnPasses::One,
        };
        let stages = |source: usize, gains: usize, held: usize| {
            [
                (68 + source, held, 262_084, Units::Serial, FrameSet::Stored),
                (68 + source, 0, 0, Units::Whole, FrameSet::Read),
                (source, 1321, 156, Units::Rows(2), FrameSet::Read),
                (source, 2244, 0, Units::Serial, FrameSet::Read),
            ]
            .map(
                |(kept_bytes, held_bytes, in_flight_bytes, units, set)| MemoryStage {
                    kept_bytes,
                    held_bytes: held_bytes + gains,
                    in_flight_bytes,
                    units,
                    set,
                },
            )
        };
        for (gains, held) in [(0, 0), (16, 0), (16, 8)] {
            let files = Some(peek(DecoderBytes::default(), gains, held));
            let run = shape(files, false).run_shape(combine, 1);
            assert_eq!(run.stages[..], stages(20, gains, held), "{gains} {held}");
            assert_eq!(run.beside_bytes, gains);
            assert_eq!(run.writes.kept_bytes, 104);
            assert_eq!(run.writes.spilled_frame_bytes, 88);
            let kept = shape(files, true).run_shape(combine, 1);
            assert_eq!(kept.writes.spilled_frame_bytes, 68);
        }
        // Frames handed over are the caller's until their own drizzle.
        let held = shape(None, false).run_shape(combine, 1);
        assert_eq!(held.stages[..], stages(0, 0, 0));
        assert_eq!(held.beside_bytes, 0);
        assert_eq!(held.writes.kept_bytes, 0);
        assert_eq!(held.writes.spilled_frame_bytes, 68);
        // The frames' scatter is 4 B a pixel of the stack beside its image, and so is each plane
        // the stack keeps, its coverage among them.
        let drizzle = shape(None, false).drizzle;
        for (stacked, scatter, trail_frames, bytes) in [
            (QualityPlanes::IMAGE_ONLY, true, 0, 2260),
            (QualityPlanes::STANDARD, false, 0, 2244 + 3 * 16),
            // A word of marks a row of the stack for each frame.
            (QualityPlanes::IMAGE_ONLY, false, 3, 2244 + 8 * 2 * 3),
        ] {
            let held = PlannedDrizzle {
                stacked,
                scatter,
                trail_frames,
                ..drizzle
            };
            assert_eq!(held.stage(0, 1).held_bytes, bytes, "{stacked:?}");
        }
        // A decoder that holds 300 000 B beside the frame it makes peaks the way at 300 020 B, past
        // the statistics' 262 172.
        let beside = DecoderBytes {
            source: 0,
            beside: 300_000,
        };
        let decoding = shape(Some(peek(beside, 0, 0)), false);
        assert_eq!(decoding.stages(combine, 1)[0].in_flight_bytes, 299_932);
    }
}
