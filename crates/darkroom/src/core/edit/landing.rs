//! [`Landing`]: what the edits of a batch came to in the document.

use std::ops::AddAssign;

use crate::core::document::Document;
use crate::core::edit::step::undo_step::UndoStep;

/// The steps a batch of edits applied, in order, and what the person lost by them.
#[derive(Debug, Default)]
pub(crate) struct Landing {
    pub(crate) steps: Vec<UndoStep>,
    /// For the note about the edit. The history does not keep them, as an undo gives them back.
    pub(crate) losses: Losses,
}

/// How many nodes, bindings and subscriptions edits took out or kept as ghosts, in every graph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Losses {
    /// The bindings an interface edit took out.
    pub(crate) dropped: usize,
    /// The bindings an update kept as ghosts.
    pub(crate) ghosted: usize,
    /// What of the nodes and definitions a paste, a place or an update brought in entering made
    /// ghosts, not what their file held as such already.
    pub(crate) entered_ghosts: usize,
}

/// How far a [`Landing`] had come, for [`Landing::take_back`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct LandingMark {
    step_count: usize,
    losses: Losses,
}

impl Landing {
    /// Apply `step` to `document` and keep it, unless it changes nothing. Whether it landed.
    pub(crate) fn land(&mut self, document: &mut Document, step: UndoStep) -> bool {
        let lands = !step.is_noop();
        if lands {
            step.apply(document);
            self.steps.push(step);
        }
        lands
    }

    pub(crate) const fn mark(&self) -> LandingMark {
        LandingMark {
            step_count: self.steps.len(),
            losses: self.losses,
        }
    }

    /// Forget what landed since `mark`, in a document the caller puts back.
    pub(crate) fn take_back(&mut self, mark: LandingMark) {
        self.steps.truncate(mark.step_count);
        self.losses = mark.losses;
    }
}

impl AddAssign for Losses {
    fn add_assign(&mut self, rhs: Self) {
        *self = Self {
            dropped: self.dropped + rhs.dropped,
            ghosted: self.ghosted + rhs.ghosted,
            entered_ghosts: self.entered_ghosts + rhs.entered_ghosts,
        };
    }
}
