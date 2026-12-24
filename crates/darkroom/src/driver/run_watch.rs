//! [`RunWatch`]: which run a [`Driver::wait_run`](crate::driver::Driver::wait_run) waits for.

use crate::gui::app::App;

/// The runs an editor asked for and the runs its worker ended, since it started. The worker
/// merges one batch's run commands into one run, and a cancel ends an asked run with no report, so
/// the two never tell by themselves whether a run is due; that one was asked for, a rise of
/// `asked` tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunCounts {
    pub(crate) asked: u64,
    pub(crate) ended: u64,
}

impl RunCounts {
    pub(crate) const fn of(app: &App) -> Self {
        Self {
            asked: app.runs_asked(),
            ended: app.run_state().runs_ended(),
        }
    }
}

/// The run the last act that asked for one asked for, until a wait sees it end.
#[derive(Debug)]
pub(super) struct RunWatch {
    seen: RunCounts,
    /// The runs ended when the act that asked for the last run began.
    awaited: Option<u64>,
}

impl RunWatch {
    /// A watch from `seen` on: what was asked for before it is over.
    pub(super) const fn new(seen: RunCounts) -> Self {
        Self {
            seen,
            awaited: None,
        }
    }

    /// Take in the counts as an act or a wait begins: runs asked for since the last note are the
    /// ones to wait for.
    pub(super) const fn note(&mut self, cur: RunCounts) {
        if cur.asked > self.seen.asked {
            self.awaited = Some(self.seen.ended);
        }
        self.seen = cur;
    }

    /// The runs ended before the one to wait for was asked for, or `None` with none to wait for.
    pub(super) const fn awaited(&self) -> Option<u64> {
        self.awaited
    }

    /// The awaited run ended.
    pub(super) const fn finish(&mut self) {
        self.awaited = None;
    }
}

#[cfg(test)]
mod tests {
    use crate::driver::run_watch::{RunCounts, RunWatch};

    /// Each row: the counts as an open, act 1, act 2 and the wait begin, and the runs ended before
    /// the awaited one was asked for. Nothing asked waits for nothing; a run act 1 asks for keeps
    /// act 1's mark, whether it ended before or after act 2, which asks for nothing; with both
    /// asking, act 2's mark counts.
    #[test]
    fn the_run_awaited_is_the_last_act_that_asked_for_one() {
        let counts = |(asked, ended)| RunCounts { asked, ended };
        for (steps, awaited) in [
            ([(4, 3), (4, 3), (4, 3), (4, 3)], None),
            ([(4, 3), (4, 3), (5, 3), (5, 4)], Some(3)),
            ([(4, 3), (4, 3), (5, 4), (5, 4)], Some(3)),
            ([(4, 3), (4, 3), (5, 4), (6, 4)], Some(4)),
        ] {
            let [open, rest @ ..] = steps.map(counts);
            let mut watch = RunWatch::new(open);
            for cur in rest {
                watch.note(cur);
            }
            assert_eq!(watch.awaited(), awaited, "{steps:?}");
            watch.finish();
            watch.note(rest[2]);
            assert_eq!(watch.awaited(), None, "{steps:?}: seen to end");
        }
    }
}
