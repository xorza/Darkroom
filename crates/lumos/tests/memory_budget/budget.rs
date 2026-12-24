//! [`Budget`]: the memory a run plans against, and the heap it may hold for it.

use lumos::{RunReport, internals};

/// The heap no plan charges: the combine's reduction scratch on each worker, the frame list, the
/// result vectors, each worker's own bookkeeping, and the triangles a registration matches, which
/// follow its stars. None grows with a frame's pixels; at the peak of a spilled registered run of
/// 40 stars they held 91 KiB.
pub(crate) const UNPLANNED_BYTES: u64 = 128 << 10;

/// A run's `memory_override`: the memory it plans as if the machine had.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Budget {
    memory_override: u64,
}

impl Budget {
    pub(crate) const fn kib(kib: u64) -> Self {
        Self {
            memory_override: kib << 10,
        }
    }

    pub(crate) const fn mib(mib: u64) -> Self {
        Self::kib(mib << 10)
    }

    pub(crate) const fn memory_override(self) -> u64 {
        self.memory_override
    }

    pub(crate) fn bytes(self) -> u64 {
        internals::usable_memory(self.memory_override)
    }

    /// Assert a run of `label` held at most `peak_bytes`: the budget, the `overcommit_bytes` it
    /// held past it when not even a stage's smallest step fit, and [`UNPLANNED_BYTES`].
    pub(crate) fn assert_within(self, label: &str, peak_bytes: usize, overcommit_bytes: u64) {
        let budget = self.bytes();
        assert!(
            peak_bytes as u64 <= budget + overcommit_bytes + UNPLANNED_BYTES,
            "{label}: the run held {peak_bytes} B at its peak, over its budget of {budget} B, \
             {overcommit_bytes} B of overcommit and {UNPLANNED_BYTES} B unplanned"
        );
    }

    /// [`Self::assert_within`] the overcommit `report` states. A resident run, which holds well
    /// below its budget, also holds no more than the peak its plan expected, past which a price
    /// undercounts; a spilled combine plans its chunks again from the frames it reads, against the
    /// budget alone.
    pub(crate) fn assert_held(self, label: &str, peak_bytes: usize, report: &RunReport) {
        self.assert_within(label, peak_bytes, report.memory.overcommit_bytes);
        if report.memory.spilled_frames == 0 {
            let planned = report
                .memory
                .planned_peak_bytes
                .expect("every entry the budget test runs plans its memory");
            assert!(
                peak_bytes as u64 <= planned + UNPLANNED_BYTES,
                "{label}: the resident run held {peak_bytes} B at its peak, over the {planned} B \
                 its plan expected and {UNPLANNED_BYTES} B unplanned"
            );
        }
    }
}
