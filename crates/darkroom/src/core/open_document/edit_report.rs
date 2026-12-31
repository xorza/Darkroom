//! [`EditReport`]: what a commit, an undo or a redo came to.

use crate::core::edit::error::EditRefusal;
use crate::core::edit::step_facts::StepFacts;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditReport {
    /// What the steps that landed changed, folded.
    pub(crate) facts: StepFacts,
    /// A step landed.
    pub(crate) committed: bool,
    /// The last edit of the batch the document refused, for a note to name.
    pub(crate) refused: Option<EditRefusal>,
}

impl EditReport {
    /// Fold in the facts of each step that landed.
    pub(super) fn landed(&mut self, steps: impl IntoIterator<Item = StepFacts>) {
        for facts in steps {
            self.facts |= facts;
            self.committed = true;
        }
    }
}
