//! [`EditReport`]: what a commit, an undo or a redo came to.

use common::ErrorChain;

use crate::core::document::touched::Touched;
use crate::core::edit::error::EditRefusal;
use crate::core::edit::landing::Losses;
use crate::core::edit::step_facts::StepFacts;
use crate::core::status_log::{StatusFamily, StatusLog};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct EditReport {
    /// What the steps that landed changed, folded.
    pub(crate) facts: StepFacts,
    /// What a commit cost the person; an undo and a redo give back what they take.
    pub(crate) losses: Losses,
    /// The last edit of the batch the document refused, for a note to name.
    pub(crate) refused: Option<EditRefusal>,
}

impl EditReport {
    /// Say what was refused and what was lost, in one note. An edit that landed whole answers the
    /// note about the one before it, and one that changed nothing leaves it.
    pub(crate) fn report(&self, status: &mut StatusLog) {
        let Losses {
            dropped,
            ghosted,
            entered_ghosts,
        } = self.losses;
        let lines = [
            self.refused
                .as_ref()
                .map(|refusal| ErrorChain::new(refusal).to_string()),
            (dropped > 0).then(|| {
                format!("the interface edit took out {dropped} binding(s) its ports no longer hold")
            }),
            (ghosted > 0).then(|| {
                format!("the update kept {ghosted} binding(s) its ports no longer hold as ghosts")
            }),
            (entered_ghosts > 0).then(|| {
                format!(
                    "what came in holds {entered_ghosts} node(s), wire(s) or value(s) \
                     kept as ghosts"
                )
            }),
        ];
        if lines.iter().any(Option::is_some) {
            status.warn_lines(StatusFamily::Edit, lines);
        } else if self.facts.touched != Touched::Nothing {
            status.clear(StatusFamily::Edit);
        }
    }
}

#[cfg(test)]
mod tests {
    use scenarium::GraphId;

    use crate::core::document::compound_side::ReadOnly;
    use crate::core::document::touched::Touched;
    use crate::core::edit::error::EditRefusal;
    use crate::core::edit::landing::Losses;
    use crate::core::edit::step_facts::{Reach, StepFacts};
    use crate::core::open_document::edit_report::EditReport;
    use crate::core::status_log::{StatusFamily, StatusLog};

    /// All that one edit has to say is one note, over the last edit's. One that landed whole takes
    /// that note down, and one that changed nothing leaves it.
    #[test]
    fn an_edit_says_all_it_has_to_in_one_note() {
        let landed = EditReport {
            facts: StepFacts {
                reach: Reach::Navigation,
                touched: Touched::Graph(GraphId::Main),
            },
            ..EditReport::default()
        };
        let refusal = EditRefusal::ReadOnly {
            why: ReadOnly::Locked,
        };
        let refused = EditReport {
            refused: Some(refusal),
            ..EditReport::default()
        };
        let lossy = EditReport {
            losses: Losses {
                dropped: 1,
                ghosted: 2,
                entered_ghosts: 3,
            },
            refused: Some(refusal),
            ..landed
        };
        let lossy_line = format!(
            "{refusal}; the interface edit took out 1 binding(s) its ports no longer hold; the \
             update kept 2 binding(s) its ports no longer hold as ghosts; what came in \
             holds 3 node(s), wire(s) or value(s) kept as ghosts"
        );
        for (report, line) in [
            (EditReport::default(), Some("before".to_owned())),
            (landed, None),
            (refused, Some(refusal.to_string())),
            (lossy, Some(lossy_line)),
        ] {
            let mut status = StatusLog::default();
            status.warn(StatusFamily::Edit, "before".to_owned());
            report.report(&mut status);
            let standing: Vec<String> = status
                .standing()
                .map(|message| message.line.to_owned())
                .collect();
            assert_eq!(standing, Vec::from_iter(line), "{report:?}");
        }
    }
}
