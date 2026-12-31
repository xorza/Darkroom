//! [`RunOutcome`]: what a completed run came to, and [`RunNote`], what of it a person has to be told.
//!
//! **A good run leaves no note**: its nodes show what they did, and with Run on Change one lands at
//! every step of a slider. A failure is always told. A missing input, or a run with nothing to do, is
//! told only of a run a person asked for, as a graph being built lacks inputs at every edit.

use std::fmt::{self, Display, Formatter};

use scenarium::{NodeExecStatus, ProgramId, RunError, RunKind, RunSummary};

use crate::core::status_log::Severity;

/// The tally of one completed run's rows, and the node a reader should look at first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunOutcome {
    /// Nodes whose lambda ran and returned.
    pub(crate) ran_count: usize,
    /// Nodes served from a cache.
    pub(crate) cached_count: usize,
    /// Nodes that failed on their own: the lambda failed, or the node's cached output no longer
    /// loads. Not the nodes that failure stopped.
    pub(crate) failed_count: usize,
    /// Nodes that never ran because a node before them failed, or one identical to them.
    pub(crate) skipped_count: usize,
    /// Nodes the run could not feed an input.
    pub(crate) missing_count: usize,
    /// The first node that failed in the run's order, else the first one missing an input: the
    /// cause a reader starts from.
    pub(crate) cause: Option<ProgramId>,
    pub(crate) cancelled: bool,
    pub(crate) kind: RunKind,
}

impl RunOutcome {
    /// The outcome of `summary`, whose rows are in the compiled order, over the nodes `counts` a
    /// person knows of.
    pub(crate) fn of(summary: &RunSummary, counts: impl Fn(ProgramId) -> bool) -> Self {
        let mut outcome = Self {
            cancelled: summary.cancelled,
            kind: summary.kind,
            ..Self::default()
        };
        let mut first_missing = None;
        for row in summary.nodes.iter().filter(|row| counts(row.program_id)) {
            match &row.status {
                None => {}
                Some(NodeExecStatus::Executed { .. }) => outcome.ran_count += 1,
                Some(NodeExecStatus::Cached) => outcome.cached_count += 1,
                Some(NodeExecStatus::MissingInputs { .. }) => {
                    outcome.missing_count += 1;
                    first_missing.get_or_insert(row.program_id);
                }
                Some(NodeExecStatus::Errored {
                    error: RunError::SkippedUpstream | RunError::SkippedTwin,
                }) => outcome.skipped_count += 1,
                Some(NodeExecStatus::Errored { .. }) => {
                    outcome.failed_count += 1;
                    outcome.cause.get_or_insert(row.program_id);
                }
            }
        }
        outcome.cause = outcome.cause.or(first_missing);
        outcome
    }

    /// What to tell of it.
    pub(crate) fn note(self) -> Option<RunNote> {
        let Self {
            ran_count,
            cached_count,
            failed_count,
            skipped_count,
            missing_count,
            cause,
            cancelled,
            kind,
        } = self;
        if failed_count > 0 {
            let ended = if cancelled { "cancelled" } else { "failed" };
            let errors = Counted(failed_count, "error", "errors");
            let line = if cancelled || skipped_count == 0 {
                format!("Run {ended}: {errors}")
            } else {
                format!("Run {ended}: {errors}, {skipped_count} skipped")
            };
            return Some(RunNote {
                severity: Severity::Error,
                line,
                cause,
            });
        }
        // A cancelled run left inputs missing because it stopped.
        if cancelled || kind == RunKind::Unasked {
            return None;
        }
        let line = if missing_count > 0 {
            format!(
                "Run incomplete: {} missing an input",
                Counted(missing_count, "node", "nodes")
            )
        } else if ran_count + cached_count == 0 {
            "Nothing to run".to_owned()
        } else {
            return None;
        };
        Some(RunNote {
            severity: Severity::Warning,
            line,
            cause,
        })
    }
}

/// What a run leaves to look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunNote {
    pub(crate) severity: Severity,
    pub(crate) line: String,
    pub(crate) cause: Option<ProgramId>,
}

#[derive(Clone, Copy, Debug)]
struct Counted(usize, &'static str, &'static str);

impl Display for Counted {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self(count, one, many) = *self;
        write!(f, "{count} {}", if count == 1 { one } else { many })
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{NodeId, ProgramId, RunKind};

    use crate::core::status_log::Severity;
    use crate::gui::state::run_state::run_outcome::{RunNote, RunOutcome};

    /// The worst of the run leads, one noun singular. A failure is told of any run, a missing input
    /// or nothing to run of one asked for, and a run that went well or stopped of none.
    #[test]
    fn a_run_tells_its_worst_and_a_good_one_nothing() {
        let cause = Some(ProgramId::from(NodeId::from_u128(1)));
        let good = RunOutcome {
            ran_count: 8,
            cached_count: 3,
            ..RunOutcome::default()
        };
        let failed = |failed_count, skipped_count, cancelled| RunOutcome {
            failed_count,
            skipped_count,
            cause,
            cancelled,
            ..good
        };
        let missing = |missing_count, cancelled| RunOutcome {
            missing_count,
            cause,
            cancelled,
            ..good
        };
        let (error, warning) = (Severity::Error, Severity::Warning);
        for (outcome, asked, refreshed) in [
            (good, None, None),
            (
                RunOutcome::default(),
                Some((warning, "Nothing to run", None)),
                None,
            ),
            (
                failed(1, 11, false),
                Some((error, "Run failed: 1 error, 11 skipped", cause)),
                Some((error, "Run failed: 1 error, 11 skipped", cause)),
            ),
            (
                failed(2, 0, false),
                Some((error, "Run failed: 2 errors", cause)),
                Some((error, "Run failed: 2 errors", cause)),
            ),
            (
                failed(1, 4, true),
                Some((error, "Run cancelled: 1 error", cause)),
                Some((error, "Run cancelled: 1 error", cause)),
            ),
            (
                missing(1, false),
                Some((warning, "Run incomplete: 1 node missing an input", cause)),
                None,
            ),
            (
                missing(2, false),
                Some((warning, "Run incomplete: 2 nodes missing an input", cause)),
                None,
            ),
            (missing(1, true), None, None),
        ] {
            for (kind, expected) in [(RunKind::Asked, asked), (RunKind::Unasked, refreshed)] {
                let expected = expected.map(|(severity, line, cause)| RunNote {
                    severity,
                    line: line.to_owned(),
                    cause,
                });
                let outcome = RunOutcome { kind, ..outcome };
                assert_eq!(outcome.note(), expected, "{outcome:?}");
            }
        }
    }
}
