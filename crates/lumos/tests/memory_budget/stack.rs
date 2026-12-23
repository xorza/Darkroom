//! Frames decoded straight into a combine: `StackConfig::stack_paths` of linear files, and the
//! calibration masters `CalibrationMasters::build` stacks from mosaics.

use std::path::PathBuf;

use lumos::{CalibrationMasters, CalibrationSet, MastersConfig, ProgressMonitor, StackConfig};

use crate::alone::alone;
use crate::budget::{Budget, UNPLANNED_BYTES};
use crate::session::Session;
use crate::star_field::{Layout, StarField};

const SIDE: usize = 160;
const FRAMES: usize = 6;

/// [`FRAMES`] linear frames stacked at a budget, spilled when they do not fit and resident when
/// they do, each within its budget and what it reports past it.
///
/// The spilled budget, 1 572 864 B, is less than its two workers take to fit two frames to the
/// reference: each holds an index of 8 bytes and four samples of 4 for each of the 25 600 pixels, a
/// mask of them, 3200 B, a histogram of 262 144, and for 3 × 3 tiles of background 1592 B, 881 336
/// in all. The run reports the 189 808 B those 1 762 672 B are past it.
///
/// The resident stack's product is then saved streamed: each HDU through one chunk of samples and
/// fits-well's encoding of it, a 102 400-byte plane each at this size, never a whole copy of every
/// HDU.
#[test]
fn a_stack_stays_within_its_budget() {
    alone(|| {
        let session = Session::new("lumos_budget_stack");
        let paths =
            StarField::new(SIDE, 30, 0x57AC).expose(session.scratch(), FRAMES, Layout::Mono);
        for (label, budget, spilled, overcommit) in [
            ("spilled", Budget::mib(2), FRAMES as u64, 189_808),
            ("resident", Budget::mib(16), 0, 0),
        ] {
            let ingest = session.ingest(budget);
            let run = session.measure(|| {
                StackConfig::light()
                    .stack_paths(&paths, &ingest, ProgressMonitor::unattended())
                    .unwrap()
            });
            let report = &run.value.report;
            assert_eq!(
                (report.memory.spilled_frames, report.memory.overcommit_bytes),
                (spilled, overcommit),
                "{label}"
            );
            budget.assert_held(label, run.peak_bytes, report);
            if spilled == 0 {
                let path = session.scratch().join("product.fits");
                let save = session.measure(|| run.value.write_fits(&path).unwrap());
                let chunks = 2 * (SIDE * SIDE * size_of::<f32>()) as u64;
                assert!(
                    save.peak_bytes as u64 <= chunks + UNPLANNED_BYTES,
                    "the save held {} B at its peak, over its two chunks of {chunks} B and \
                     {UNPLANNED_BYTES} B unplanned",
                    save.peak_bytes
                );
            }
        }
    });
}

/// A master dark stacked from [`FRAMES`] mosaics stays within a budget that holds every stage's
/// smallest step, whichever tier its frames take: the masters report no overcommit to allow for.
#[test]
fn a_master_stays_within_its_budget() {
    alone(|| {
        let session = Session::new("lumos_budget_master");
        let darks =
            StarField::new(SIDE, 0, 0xDA4C).expose(session.scratch(), FRAMES, Layout::Mosaic);
        let budget = Budget::mib(2);
        let ingest = session.ingest(budget);
        let none: &[PathBuf] = &[];
        let run = session.measure(|| {
            CalibrationMasters::build(
                CalibrationSet {
                    dark: darks.as_slice(),
                    flat: none,
                    bias: none,
                    flat_dark: none,
                },
                &MastersConfig::default(),
                &ingest,
                ProgressMonitor::unattended(),
            )
            .unwrap()
        });
        budget.assert_within("master dark", run.peak_bytes, 0);
    });
}
