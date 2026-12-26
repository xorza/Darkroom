use imaginarium::{ChannelLayout, PlanarDesc};

use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::Demosaic;
use crate::image::cfa::demosaic::bayer::rcd;
use crate::image::cfa::demosaic::xtrans::markesteijn;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::cfa::mosaic::Mosaic;
use crate::internals::cfa::XTRANS_PATTERN;
use crate::memory;
use crate::memory::budget::Budget;
use crate::memory::memory_footprint::MemoryFootprint;
use crate::memory::memory_stage::{FrameSet, MIN_CHUNK_ROWS, MemoryStage, Placement, Units, Width};
use crate::memory::run_plan::{RunPlan, StagePlan};
use crate::stack_product::quality_planes::QualityPlanes;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
/// The detector's planes these plans are written for; its own count is pinned against the
/// planner in `star_detection::tests::pool_working_set`.
const DETECTOR_PLANES: usize = 7;
const FRAME_99MIB: usize = 6240 * 4160 * size_of::<f32>();

const PREPARE: usize = 0;
const WARP: usize = 1;

#[test]
fn usable_keeps_one_quarter_as_headroom_without_overflow() {
    assert_eq!(
        memory::usable(8 * 1024 * 1024 * 1024),
        6 * 1024 * 1024 * 1024
    );
    assert_eq!(memory::usable(u64::MAX), 13_835_058_055_282_163_711);
}

/// Each stage's width by hand. `FRAME_99MIB` is 99.02 MiB, so a transient of two is 198.05 MiB.
/// - 20 736 MiB usable: 20 resident frames take 1980.5, leaving 18 755.5 for 94 transients: the 16
///   workers bind.
/// - 19 200 MiB usable is less than 200 resident frames' 19 804.7: no room, pinned to 1, and the
///   200 frames and the one transient, 20 974 387 200 B, are 841 728 000 B past it.
/// - 3 GiB: three 1 GiB transients, one 2 GiB one, and fifteen of the 99 MiB frame's, of which the
///   8 workers bind. 1.5 GiB: one 1 GiB transient. 6 GiB: six.
/// - Spilled, a frame in work holds itself too: 1 GiB kept and 1 GiB in flight are 2 GiB a unit,
///   three in 6 GiB.
/// - Nothing usable: still one, 1 GiB past the budget, so the run makes progress.
/// - A stage one frame at a time runs one, and a stage with no work of its own holds its own bytes
///   beside the set and nothing more.
#[test]
fn a_stage_runs_as_wide_as_its_budget_leaves() {
    let gib = GIB as usize;
    let frames = |kept, in_flight| MemoryStage {
        kept_bytes: kept,
        held_bytes: 0,
        in_flight_bytes: in_flight,
        units: Units::Frames,
        set: FrameSet::Stored,
    };
    let whole = |set_bytes| (Placement::Whole, set_bytes);
    let part = (Placement::Part, 0);
    for (stage, (placement, set_bytes), usable, workers, expected) in [
        (
            frames(FRAME_99MIB, 2 * FRAME_99MIB),
            whole(20 * FRAME_99MIB as u64),
            20_736 * MIB,
            16,
            (16, 0),
        ),
        (
            frames(FRAME_99MIB, 2 * FRAME_99MIB),
            whole(200 * FRAME_99MIB as u64),
            19_200 * MIB,
            16,
            (1, 841_728_000),
        ),
        (frames(gib, gib), whole(0), 3 * GIB, 64, (3, 0)),
        (frames(gib, 2 * gib), whole(0), 3 * GIB, 64, (1, 0)),
        (
            frames(FRAME_99MIB, 2 * FRAME_99MIB),
            whole(0),
            3 * GIB,
            8,
            (8, 0),
        ),
        (frames(gib, gib), whole(0), 3 * GIB / 2, 16, (1, 0)),
        (frames(gib, gib), whole(0), 6 * GIB, 16, (6, 0)),
        (frames(gib, gib), part, 6 * GIB, 16, (3, 0)),
        (frames(gib, gib), whole(0), 0, 16, (1, GIB)),
        (
            MemoryStage {
                units: Units::Serial,
                set: FrameSet::Stored,
                ..frames(gib, gib)
            },
            whole(0),
            6 * GIB,
            16,
            (1, 0),
        ),
        (
            MemoryStage {
                held_bytes: 2 * gib,
                units: Units::Whole,
                set: FrameSet::Read,
                ..frames(gib, gib)
            },
            part,
            GIB,
            16,
            (1, GIB),
        ),
    ] {
        let width = stage.width(Budget::new(usable, workers), 1000, placement, set_bytes);
        assert_eq!(
            (width.units, width.overcommit_bytes),
            expected,
            "{stage:?} {placement:?}, {usable} B, {workers} workers"
        );
    }
}

/// A stack decoded straight into the combine fits when its frames, one decode's statistics
/// scratch and the combine's resident output all fit. Ten 4 MiB frames are 40 MiB, one scratch
/// frame makes the decode peak 44, and two output planes make the combine peak 48: 48 MiB usable
/// is the boundary. The normalization is done before the output is allocated, so the larger of
/// the two counts: two planes of it beside two of output fit as two of output alone, a third does
/// not.
///
/// A masked frame's quality planes are resident, the scratch is one plain frame on top: 30 MiB
/// resident, 31 MiB at the decode's peak.
#[test]
fn a_decoded_stack_charges_its_frames_scratch_and_output() {
    let frame = plane(4);
    let stack = |kept, scratch, output_planes: usize, normalization_planes: usize| {
        DecodedStack {
            kept,
            scratch,
            output_bytes: output_planes * frame,
            normalization_bytes: normalization_planes * frame,
        }
        .stages()
    };
    let resident = |stages: &[MemoryStage], usable| {
        RunPlan::of(10, 0, stages, Budget::new(usable, 8)).is_whole()
    };
    let boundary = 48 * MIB;
    assert!(resident(&stack(frame, frame, 2, 0), boundary));
    assert!(!resident(&stack(frame, frame, 2, 0), boundary - 1));
    assert!(resident(&stack(frame, frame, 0, 0), boundary - 1));
    assert!(!resident(&stack(frame, frame, 3, 0), boundary));
    assert!(resident(&stack(frame, frame, 2, 2), boundary));
    assert!(!resident(&stack(frame, frame, 2, 3), boundary));

    let masked = stack(3 * plane(1), plane(1), 0, 0);
    assert!(resident(&masked, 31 * MIB));
    assert!(!resident(&masked, 31 * MIB - 1));

    // Saturating arithmetic: a frame count no budget can hold never wraps into "fits".
    assert!(
        !RunPlan::of(
            2,
            0,
            &stack(usize::MAX, 1, 0, 0),
            Budget::new(memory::usable(u64::MAX), 8)
        )
        .is_whole()
    );
}

/// The combine's output planes are charged beside the warped frames: at `QualityPlanes::STANDARD`
/// an RGB output is 3 × (image, weight, variance) + coverage = 10 planes and a flag byte a pixel,
/// ¼ plane, which flips a set the warp stage alone would keep in RAM.
///
/// Mono, five frames, one worker: the decode peaks at 5 frames + its 1P statistics copy and the 7P
/// detector = 13P; the warp at 5 × 3¼P warped + its 1P source = 17¼P; and the combine at 16¼P + the
/// output's 10¼P = 26½P, which decides. In quarter planes: 106 and 69.
#[test]
fn a_warped_run_charges_the_combine_output() {
    let plane_bytes = plane(10);
    let output = QualityPlanes::STANDARD.pixel_bytes(3, 1, 1) * plane_bytes / size_of::<f32>();
    assert_eq!(output, 10 * plane_bytes + plane_bytes / 4);
    let resident = |output_bytes, usable| {
        RunPlan::of(
            5,
            0,
            &found_reference(plane_bytes, mono(plane_bytes), output_bytes),
            Budget::new(usable, 1),
        )
        .is_whole()
    };
    let quarter = plane_bytes as u64 / 4;
    assert!(resident(output, 106 * quarter));
    assert!(!resident(output, 106 * quarter - 1));
    assert!(resident(0, 69 * quarter));
    assert!(!resident(0, 69 * quarter - 1));
}

/// 30 RGB frames that the caller holds, eight workers: planes of 96 MiB, frames of 288 MiB. The
/// reading already left the 30 × 288 = 8640 MiB of inputs out. A warped frame is 288 + 2 × 96 + 24
/// = 504 MiB, less the 288 MiB source it frees: 30 × 216 = 6480 MiB, plus one source in work, 288
/// MiB, is the warp's 6768 MiB floor. The decode keeps nothing the caller did not hold and adds the
/// statistics copy and the detector, 288 + 672 = 960 MiB. The run stays resident at a budget of
/// exactly 6768 MiB, seven decodes and one warp wide, and spills a byte below it. Charged as frames
/// the run decodes, the warp needs 30 × 504 + 288 = 15 408 MiB.
#[test]
fn held_frames_are_charged_only_what_the_run_adds() {
    let (plane_bytes, frame_bytes) = (plane(96), plane(288));
    let decode = MemoryFootprint {
        kept: frame_bytes,
        peak: 2 * frame_bytes,
    };
    let held = |held: usize| {
        let mut stages = found_reference(plane_bytes, decode, 0);
        for stage in &mut stages {
            stage.kept_bytes -= held;
        }
        stages
    };
    assert_eq!(warped(plane_bytes, frame_bytes), plane(504));
    let peak = 6_768 * MIB;
    let plan = RunPlan::of(30, 0, &held(frame_bytes), Budget::new(peak, 8));
    assert!(plan.is_whole());
    assert_eq!(
        (
            plan.stage(PREPARE).width.units,
            plan.stage(WARP).width.units
        ),
        (7, 1)
    );
    assert!(!RunPlan::of(30, 0, &held(frame_bytes), Budget::new(peak - 1, 8)).is_whole());
    assert!(!RunPlan::of(30, 0, &held(0), Budget::new(peak, 8)).is_whole());
    assert!(RunPlan::of(30, 0, &held(0), Budget::new(15_408 * MIB, 8)).is_whole());
}

/// One pass over ten frames of 10 MiB planes, eight threads: a decode peaks at 7P, the
/// detector holds 7P, and a warped frame is 5¼P. A worker holds 14P, and on the spill tier its 5¼P
/// warp buffers too. Resident needs the 52½P warped set beside one worker, 66½P, where one worker
/// fits; at 164½P all eight do. A byte below 66½P the run spills, and three 19¼P workers fit; at
/// 10P not even one does, and it holds 9¼P past the budget. A normalization of 20P beside the
/// warped set, 72½P, keeps the run off the resident tier at 66½P; one of 30P on the spill tier
/// holds 20P past a 10P budget. So does a stage of 40P after the combine hold 30P past it.
#[test]
fn a_single_pass_holds_the_warped_set_beside_its_workers() {
    let plane_bytes = plane(10);
    let quarter = plane_bytes as u64 / 4;
    let pass = |normalization_planes: usize| {
        let decode = three_channel(plane_bytes, 7).beside(3 * plane_bytes);
        let warped = warped(plane_bytes, 3 * plane_bytes);
        [
            MemoryStage {
                kept_bytes: warped,
                held_bytes: 0,
                in_flight_bytes: decode.peak + DETECTOR_PLANES * plane_bytes,
                units: Units::Frames,
                set: FrameSet::Stored,
            },
            normalize(warped, normalization_planes * plane_bytes),
            combine(warped, 0),
        ]
    };
    let at = |stages: &[MemoryStage], quarters: u64| {
        RunPlan::of(10, 0, stages, Budget::new(quarters * quarter, 8))
    };
    let width = |plan: RunPlan| (plan.is_whole(), plan.stage(0).width.units);
    assert_eq!(width(at(&pass(0), 266)), (true, 1));
    assert_eq!(width(at(&pass(0), 658)), (true, 8));
    assert_eq!(width(at(&pass(0), 265)), (false, 3));
    assert_eq!(at(&pass(0), 266).other_overcommit, 0);
    assert_eq!(at(&pass(0), 40).other_overcommit, 37 * quarter);

    assert!(!at(&pass(20), 266).is_whole());
    assert!(at(&pass(20), 290).is_whole());
    assert_eq!(at(&pass(30), 40).other_overcommit, 80 * quarter);

    let [prepare, normalize, combine] = pass(0);
    let drizzle = MemoryStage {
        kept_bytes: 0,
        held_bytes: 40 * plane_bytes,
        in_flight_bytes: 0,
        units: Units::Serial,
        set: FrameSet::Stored,
    };
    let drizzled = [prepare, normalize, combine, drizzle];
    assert_eq!(at(&drizzled, 40).other_overcommit, 120 * quarter);
}

/// The combine's rows by hand, spilled: the budget left after the planes it holds, over the bytes a
/// row of every input plane costs, floored at `MIN_CHUNK_ROWS` unless the image has fewer, and what
/// the floor holds past the budget.
/// - 6000 px × 60 planes (3 channels × 20 frames) × 4 B = 1 440 000 B a row: 6 GiB is 4473.9 rows,
///   768 MiB is 559.2, 192 MiB is 139.8, of the image's 20 000; of 100, all 100.
/// - 6000 px × 20 mono planes = 480 000 B a row: 6 GiB is 13 421.8 rows.
/// - Nothing usable: the floor, 64 rows of 800 B past it.
/// - 786 432 B usable; six resident 100×200 planes take 480 000, and nine input planes cost 3600 B a
///   row, so 85 whole rows fit. A resident flag plane adds 20 000 B, which leaves 79; 108 000 B the
///   run holds beside the pass leave 198 432 B, 55 rows, under the floor: 64 rows of 3600 B,
///   480 000 + 108 000 + 230 400 − 786 432 = 31 968 B over.
/// - Ten resident planes take 800 000 B, past the budget: the floor, holding 64 rows of 3600 B
///   beside them, 800 000 + 230 400 − 786 432 = 243 968 B over.
/// - A 30-row image whose 60 resident planes take 720 000 B fits 18 rows; under the floor it holds
///   its 30 rows, 720 000 + 108 000 − 786 432 = 41 568 B over.
/// - A row of no pixels costs nothing: every row at once.
#[test]
fn combine_rows_match_budget_arithmetic() {
    let rows = |input_planes: usize,
                resident_planes: usize,
                flags: usize,
                beside: usize,
                width: usize,
                height: usize| {
        MemoryStage {
            kept_bytes: 0,
            held_bytes: (resident_planes * size_of::<f32>() + flags) * width * height + beside,
            in_flight_bytes: input_planes * size_of::<f32>() * width,
            units: Units::Rows(height),
            set: FrameSet::Read,
        }
    };
    let fits = |units| Width {
        units,
        overcommit_bytes: 0,
    };
    let floor = |overcommit_bytes| Width {
        units: MIN_CHUNK_ROWS,
        overcommit_bytes,
    };
    for (stage, usable, expected) in [
        (rows(60, 0, 0, 0, 6000, 20_000), 6 * GIB, fits(4473)),
        (rows(60, 0, 0, 0, 6000, 20_000), 768 * MIB, fits(559)),
        (rows(60, 0, 0, 0, 6000, 20_000), 192 * MIB, fits(139)),
        (rows(60, 0, 0, 0, 6000, 100), 6 * GIB, fits(100)),
        (rows(20, 0, 0, 0, 6000, 20_000), 6 * GIB, fits(13_421)),
        (rows(2, 0, 0, 0, 100, 100), 0, floor(64 * 800)),
        (rows(9, 6, 0, 0, 100, 200), 786_432, fits(85)),
        (rows(9, 6, 1, 0, 100, 200), 786_432, fits(79)),
        (rows(9, 6, 0, 108_000, 100, 200), 786_432, floor(31_968)),
        (rows(9, 10, 0, 0, 100, 200), 786_432, floor(243_968)),
        (
            rows(9, 60, 0, 0, 100, 30),
            786_432,
            Width {
                units: 30,
                overcommit_bytes: 41_568,
            },
        ),
        (rows(60, 3, 0, 0, 0, 100), 6 * GIB, fits(100)),
    ] {
        assert_eq!(
            stage.width(Budget::new(usable, 1), 1, Placement::Part, 0),
            expected,
            "{stage:?} at {usable} B"
        );
    }
}

/// The planes the boundary arithmetic below is written in: a mono frame keeps and peaks at its one
/// plane; both demosaics keep 3 and peak at 4, plus the tile buffers of each worker.
#[test]
fn demosaic_costs_in_planes() {
    let plane_bytes = plane(10);
    assert_eq!(mono(plane_bytes), MemoryFootprint::kept(plane_bytes));
    for (cfa_type, workspace) in [
        (
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            rcd::test_internals::workspace_bytes(4),
        ),
        (
            CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
            markesteijn::test_internals::workspace_bytes(MarkesteijnPasses::One, 4),
        ),
    ] {
        assert_eq!(
            demosaic(cfa_type, plane_bytes),
            MemoryFootprint {
                kept: 3 * plane_bytes,
                peak: 4 * plane_bytes + workspace,
            }
        );
    }
    // A warped frame is its output, two quality planes and a quarter-plane of flags: 3¼P mono, 5¼P
    // color, 13 and 21 quarter planes.
    let quarter = plane_bytes / 4;
    assert_eq!(warped(plane_bytes, plane_bytes), 13 * quarter);
    assert_eq!(warped(plane_bytes, 3 * plane_bytes), 21 * quarter);
}

/// 100 MiB planes, ten frames of a 22P decode, eight workers, 61.44P usable. The warped set is
/// 52½P and one warp's 3P source beside it 55½P; the decode pass 30P + one 26P transient, 56P:
/// the run stays resident, one decode wide in the 31.44P beside the frames, and two warps wide in
/// the 8.94P beside the warped set.
#[test]
fn a_set_whose_warped_frames_fit_stays_resident_and_narrows_its_warp() {
    let plane_bytes = plane(100);
    let plan = RunPlan::of(
        10,
        0,
        &found_reference(plane_bytes, three_channel(plane_bytes, 22), 0),
        Budget::new(memory::usable(8 * GIB), 8),
    );
    assert!(plan.is_whole());
    assert_eq!(
        (
            plan.stage(PREPARE).width.units,
            plan.stage(WARP).width.units
        ),
        (1, 2)
    );
}

/// 100 MiB planes, ten frames, eight workers, 61.44P usable; each run stays resident.
/// - Mono: the decode pass is 10P + 8P (its 1P statistics copy and the 7P detector), the warp
///   32½P + 1P. Decodes take 8P each from the 51.44P beyond the frames: six. The warp's 1P sources
///   fit all eight workers in the 28.94P beyond the warped set.
/// - The 7P decode: 30P + 11P; its warp 52½P + 3P. Decodes take 11P each of 31.44P: two. Warps
///   take 3P each of 8.94P: two.
/// - The 22P decode: 26P a decode, one; warps as the 7P one's, two.
#[test]
fn widths_follow_each_demosaics_peak() {
    let plane_bytes = plane(100);
    for (decode, expected) in [
        (mono(plane_bytes), (6, 8)),
        (three_channel(plane_bytes, 7), (2, 2)),
        (three_channel(plane_bytes, 22), (1, 2)),
    ] {
        let plan = RunPlan::of(
            10,
            0,
            &found_reference(plane_bytes, decode, 0),
            Budget::new(memory::usable(8 * GIB), 8),
        );
        assert!(plan.is_whole(), "{decode:?}");
        assert_eq!(
            (
                plan.stage(PREPARE).width.units,
                plan.stage(WARP).width.units
            ),
            expected,
            "{decode:?}"
        );
    }
}

/// 10 MiB planes, five frames of a 22P decode, eight workers, 614.4P usable: the decode pass is 15P
/// + 26P and the warp 26¼P + 3P, so it fits, and the frame count binds both widths.
#[test]
fn small_set_uses_all_workers_in_ram() {
    let plane_bytes = plane(10);
    let plan = RunPlan::of(
        5,
        0,
        &found_reference(plane_bytes, three_channel(plane_bytes, 22), 0),
        Budget::new(memory::usable(8 * GIB), 8),
    );
    assert!(plan.is_whole());
    assert_eq!(
        (
            plan.stage(PREPARE).width.units,
            plan.stage(WARP).width.units
        ),
        (5, 5)
    );
}

/// 10 MiB planes, five frames, four workers. Each demosaic's RAM-tier boundary is its larger floor:
/// the 22P decode's pass, 5 × 3P + 26P = 41P, above its warp's 5 × 5¼P + 3P = 29¼P; the 7P one's
/// warp, 29¼P, above its 26P decode pass; mono's warp, 5 × 3¼P + 1P = 17¼P, above its 13P decode
/// pass. In quarter planes: 164, 117 and 69.
///
/// At 41P all three fit, and their decode transients buy different widths from what the resident
/// outputs leave: the 22P decode's 26P one of 26P, the 7P one's 11P two, mono's 8P four of 36P.
/// Room scales the 22P decode's width: 67P leaves 52P, two transients; 93P leaves 78P, three.
#[test]
fn ram_tier_respects_algorithm_specific_boundaries() {
    let plane_bytes = plane(10);
    let quarter = plane_bytes as u64 / 4;
    let plan = |decode, usable| {
        RunPlan::of(
            5,
            0,
            &found_reference(plane_bytes, decode, 0),
            Budget::new(usable, 4),
        )
    };
    for (decode, boundary) in [
        (three_channel(plane_bytes, 22), 164),
        (three_channel(plane_bytes, 7), 117),
        (mono(plane_bytes), 69),
    ] {
        assert!(plan(decode, boundary * quarter).is_whole(), "{decode:?}");
        assert!(
            !plan(decode, boundary * quarter - 1).is_whole(),
            "{decode:?}"
        );
    }
    for (decode, width) in [
        (three_channel(plane_bytes, 22), 1),
        (three_channel(plane_bytes, 7), 2),
        (mono(plane_bytes), 4),
    ] {
        assert_eq!(
            plan(decode, 164 * quarter).stage(PREPARE).width.units,
            width,
            "{decode:?}"
        );
    }
    for (planes, width) in [(67, 2), (93, 3)] {
        assert_eq!(
            plan(three_channel(plane_bytes, 22), planes * 4 * quarter)
                .stage(PREPARE)
                .width
                .units,
            width
        );
    }
}

/// Ten frames of 3 B prepared and 5 B warped, nothing else held, on one worker: in 40 B all ten
/// wait, 30 B and the 5 B of a warp in work, and seven stay warped, (40 − 5)/5, 40 B at the peak;
/// in 55 B every one does; in none, none, the narrowest warp 5 B past it. In 20 B five wait, beside
/// the 5 B of a warp, and three stay.
///
/// A combine that holds 12 B leaves five of the seven, (40 − 12)/5, and one that copies 2 B a row
/// of the ten, of its ten rows all, four: (40 − 12 − 20)/5 is 1. A stage that reads 5 B a frame and
/// leaves 2 is held to the 5. The copying one then takes 5 + 12 B and 2 a row for the nine frames
/// it copies, 1.8 rounded up, 37 at the peak.
///
/// Planned again with six of the prepared in memory, 18 B, the warp keeps the same seven of 40 B.
/// Of 20 B, two are left beside them, no warp's 5: it runs one wide, 3 B past.
#[test]
fn a_set_too_large_is_kept_in_part() {
    let stored = |kept| MemoryStage {
        kept_bytes: kept,
        held_bytes: 0,
        in_flight_bytes: 0,
        units: Units::Frames,
        set: FrameSet::Stored,
    };
    let read = |kept, held, in_flight| MemoryStage {
        kept_bytes: kept,
        held_bytes: held,
        in_flight_bytes: in_flight,
        units: Units::Rows(10),
        set: FrameSet::Read,
    };
    let (prepare, warp) = (stored(3), stored(5));
    for (stages, before_bytes, usable, resident, peak, overcommit) in [
        (&[prepare, warp][..], 0, 40, &[10, 7][..], 40, 0),
        (&[prepare, warp], 0, 55, &[10, 10], 50, 0),
        (&[prepare, warp], 0, 20, &[5, 3], 20, 0),
        (&[prepare, warp], 0, 0, &[0, 0], 5, 5),
        (&[prepare, warp, read(5, 12, 0)], 0, 40, &[10, 5, 5], 37, 0),
        (&[prepare, warp, read(2, 12, 0)], 0, 40, &[10, 5, 5], 37, 0),
        (&[prepare, warp, read(5, 12, 2)], 0, 40, &[10, 1, 1], 37, 0),
        (&[warp], 18, 40, &[7], 40, 0),
        (&[warp], 18, 20, &[3], 23, 3),
    ] {
        let plan = RunPlan::of(10, before_bytes, stages, Budget::new(usable, 1));
        let kept: Vec<usize> = (0..stages.len())
            .map(|stage| plan.stage(stage).resident_frames)
            .collect();
        assert_eq!(kept, resident, "{stages:?} in {usable} B");
        assert_eq!(
            (plan.peak_bytes, plan.other_overcommit),
            (peak, overcommit),
            "{stages:?} in {usable} B"
        );
        let spilled: usize = stages
            .iter()
            .zip(resident)
            .filter(|(stage, _)| stage.set == FrameSet::Stored)
            .map(|(_, resident)| 10 - resident)
            .sum();
        assert_eq!(plan.spilled_frames(), spilled.min(10));
        assert_eq!(plan.is_whole(), spilled == 0);
    }
}

/// For every frame size, count, worker count and budget, what each stage holds at its width, the
/// frames in memory with it, stays within the budget above its narrowest step; at that step the
/// width reports what is past it. Below the most units a stage runs, one more passes the budget,
/// but where frames of its own set took what was left. Swept over the pipeline's stages for each
/// demosaic and the fixed decodes, and over stacks decoded straight into the combine, each ending
/// in a combine of 4000 rows that copy every frame's plane.
#[test]
fn a_plan_never_overshoots_its_budget() {
    const ROWS: usize = 4000;
    for &plane_mib in &[16u64, 64, 100, 400] {
        let plane_bytes = plane(plane_mib);
        for &frames in &[4usize, 12, 30, 60] {
            let runs: Vec<Vec<MemoryStage>> = [
                mono(plane_bytes),
                demosaic(
                    CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
                    plane_bytes,
                ),
                demosaic(CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)), plane_bytes),
                three_channel(plane_bytes, 7),
                three_channel(plane_bytes, 22),
            ]
            .map(|decode| found_reference(plane_bytes, decode, plane_bytes).to_vec())
            .into_iter()
            .chain([DecodedStack {
                kept: plane_bytes,
                scratch: plane_bytes,
                output_bytes: 0,
                normalization_bytes: 0,
            }
            .stages()
            .to_vec()])
            .collect();
            for mut stages in runs {
                let combine = stages.last_mut().unwrap();
                combine.units = Units::Rows(ROWS);
                combine.in_flight_bytes = frames * 2 * plane_bytes / ROWS;
                for &workers in &[1usize, 8, 32] {
                    for &budget_gib in &[1u64, 2, 4, 8, 16, 64] {
                        let budget = Budget::new(memory::usable(budget_gib * GIB), workers);
                        assert_within(&stages, frames, budget);
                    }
                }
            }
        }
    }
}

/// Hold the plan of `frames` through `stages` to `budget`, as
/// [`a_plan_never_overshoots_its_budget`] says.
fn assert_within(stages: &[MemoryStage], frames: usize, budget: Budget) {
    let plan = RunPlan::of(frames, 0, stages, budget);
    let usable = budget.usable();
    let mut before = 0;
    for (idx, stage) in stages.iter().enumerate() {
        let StagePlan {
            width: Width {
                units,
                overcommit_bytes,
            },
            resident_frames,
            ..
        } = plan.stage(idx);
        let whole = resident_frames == frames;
        let kept = resident_frames as u64 * stage.kept_bytes as u64;
        let set = before.max(kept);
        before = kept;
        let (floor, most, per_unit) = match stage.units {
            Units::Frames => (1, workers_of(budget, frames), {
                stage.in_flight_bytes + if whole { 0 } else { stage.kept_bytes }
            }),
            Units::Rows(rows) => (MIN_CHUNK_ROWS.min(rows), rows, {
                (stage.in_flight_bytes * (frames - resident_frames)).div_ceil(frames)
            }),
            Units::Serial | Units::Whole => (1, 1, 0),
        };
        let holds = |units: usize| set + stage.held_bytes as u64 + (units * per_unit) as u64;
        let label = format!("stage {idx} of {stages:?}, {frames} frames in {budget:?}");
        assert!((floor..=most).contains(&units), "{label}");
        assert!(plan.peak_bytes >= holds(units), "{label}");
        if units > floor {
            assert!(holds(units) <= usable, "{label}");
            assert_eq!(overcommit_bytes, 0, "{label}");
        } else {
            assert_eq!(
                overcommit_bytes,
                holds(floor).saturating_sub(usable),
                "{label}"
            );
        }
        let frames_took_it = stage.set == FrameSet::Stored && !whole && resident_frames > 0;
        if units < most && !frames_took_it {
            assert!(holds(units + 1) > usable, "{label}");
        }
    }
}

fn workers_of(budget: Budget, frames: usize) -> usize {
    budget.workers().min(frames)
}

/// 100 MiB planes, twenty frames of a 22P decode, sixteen workers.
/// - 15.36P usable: spilled, under one 29P decode and two 8¼P warps; both pinned or bound to 1, the
///   decode 13.64P past the budget, 1364 MiB.
/// - 122.88P: the warp, 105P + 3P, and the decode, 60P + 26P, fit; the decode is two wide in the
///   62.88P beside the frames, the warp five in the 17.88P beside the warped set.
/// - 2⁵⁰ B: everything fits and the workers bind.
#[test]
fn budget_flips_the_tier_and_scales_the_widths() {
    let plane_bytes = plane(100);
    let stages = found_reference(plane_bytes, three_channel(plane_bytes, 22), 0);
    for (usable, resident, widths, overcommit) in [
        (memory::usable(2 * GIB), false, (1, 1), 1364 * MIB),
        (memory::usable(16 * GIB), true, (2, 5), 0),
        (1 << 50, true, (16, 16), 0),
    ] {
        let plan = RunPlan::of(20, 0, &stages, Budget::new(usable, 16));
        assert_eq!(
            (
                plan.is_whole(),
                (
                    plan.stage(PREPARE).width.units,
                    plan.stage(WARP).width.units
                ),
                plan.other_overcommit
            ),
            (resident, widths, overcommit),
            "{usable} B"
        );
    }
}

fn plane(mib: u64) -> usize {
    (mib * MIB) as usize
}

/// What each demosaic holds for a frame of `plane_bytes` planes, from the demosaics' own
/// accounting, on a one-row frame and four workers.
fn demosaic(cfa_type: CfaType, plane_bytes: usize) -> MemoryFootprint {
    Demosaic::of(cfa_type, MarkesteijnPasses::One).footprint(
        PlanarDesc::new((plane_bytes / size_of::<f32>(), 1), ChannelLayout::Mono),
        4,
    )
}

fn mono(plane_bytes: usize) -> MemoryFootprint {
    demosaic(CfaType::Mono, plane_bytes)
}

/// A three-channel decode that peaks at `planes` planes. Fixed, where the demosaics' own peaks
/// carry the workers' tile buffers: 7 is the planner under a decode heavier than its output and its
/// statistics, 22 under one far heavier.
const fn three_channel(plane_bytes: usize, planes: usize) -> MemoryFootprint {
    MemoryFootprint {
        kept: 3 * plane_bytes,
        peak: planes * plane_bytes,
    }
}

/// A warped frame of `output_bytes` whose planes are `plane_bytes`: its output, its coverage and
/// confidence, and a flag byte a pixel; no gain.
const fn warped(plane_bytes: usize, output_bytes: usize) -> usize {
    output_bytes + 2 * plane_bytes + plane_bytes / size_of::<f32>()
}

/// The stages `AlignStackConfig::calibrate_align_stack_paths` plans with the reference found,
/// cosmic rays off: the decode raised to the statistics' copy of every channel beside the frame —
/// at these sizes more than the noise estimate holds — and the detector's planes beside each
/// decode; the warp of the demosaiced output, its source in hand; no normalization; a combine
/// holding `output_bytes`.
fn found_reference(
    plane_bytes: usize,
    decode: MemoryFootprint,
    output_bytes: usize,
) -> [MemoryStage; 4] {
    let prepared = decode.beside(decode.kept);
    let warped = warped(plane_bytes, decode.kept);
    [
        MemoryStage {
            kept_bytes: prepared.kept,
            held_bytes: 0,
            in_flight_bytes: prepared.transient() + DETECTOR_PLANES * plane_bytes,
            units: Units::Frames,
            set: FrameSet::Stored,
        },
        MemoryStage {
            kept_bytes: warped,
            held_bytes: 0,
            in_flight_bytes: prepared.kept,
            units: Units::Frames,
            set: FrameSet::Stored,
        },
        normalize(warped, 0),
        combine(warped, output_bytes),
    ]
}

/// A stack decoded straight into the combine: each frame kept at `kept` with `scratch` of
/// statistics beside it; a normalization holding `normalization_bytes`; a combine holding
/// `output_bytes`.
#[derive(Debug, Clone, Copy)]
struct DecodedStack {
    kept: usize,
    scratch: usize,
    output_bytes: usize,
    normalization_bytes: usize,
}

impl DecodedStack {
    const fn stages(self) -> [MemoryStage; 3] {
        let Self {
            kept,
            scratch,
            output_bytes,
            normalization_bytes,
        } = self;
        [
            MemoryStage {
                kept_bytes: kept,
                held_bytes: 0,
                in_flight_bytes: scratch,
                units: Units::Frames,
                set: FrameSet::Stored,
            },
            normalize(kept, normalization_bytes),
            combine(kept, output_bytes),
        ]
    }
}

const fn normalize(kept: usize, held: usize) -> MemoryStage {
    MemoryStage {
        kept_bytes: kept,
        held_bytes: held,
        in_flight_bytes: 0,
        units: Units::Whole,
        set: FrameSet::Read,
    }
}

/// A combine of one row, so its chunks cost nothing beside the planes it holds.
const fn combine(kept: usize, held: usize) -> MemoryStage {
    MemoryStage {
        kept_bytes: kept,
        held_bytes: held,
        in_flight_bytes: 0,
        units: Units::Rows(1),
        set: FrameSet::Read,
    }
}
