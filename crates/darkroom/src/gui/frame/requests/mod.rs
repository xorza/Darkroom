//! The frame's pending requests: everything a UI surface asked for, in the order it asked.

use std::collections::VecDeque;
use std::mem;

use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::step_facts::{Reach, StepFacts};
use crate::gui::frame::app_command::AppCommand;

/// A frame's requests, in the order they were raised.
///
/// A surface pushes and moves on, on one queue per taker, and picks it by what it asks for, never by
/// where it sits. Nothing is dropped or reordered within a queue. Across the two there is no order to
/// keep.
#[derive(Debug, Default)]
pub(crate) struct Requests {
    /// What is asked of the open document, drained after each action of an update and as its
    /// panes settle.
    pub(crate) document: DocumentQueue,
    /// What is asked of the shell, which `App` runs after each action, as each needs `&mut App`, a
    /// blocking dialog, or both.
    app: VecDeque<AppCommand>,
    /// An edit changed what a run reads; taken before each app command, so a run asked for next
    /// pays the refresh the edit owes.
    program_changed: bool,
}

impl Requests {
    /// Queue a side effect for `App` to run in its update.
    pub(crate) fn push_app(&mut self, command: AppCommand) {
        self.app.push_back(command);
    }

    /// Take the next app-tier command, in the order raised. One at a time, as running a command
    /// needs `&mut App`, which owns the queue. A `VecDeque`, as `Vec::remove(0)` is O(n).
    pub(crate) fn pop_app(&mut self) -> Option<AppCommand> {
        self.app.pop_front()
    }

    /// Note what the edits behind `facts` changed of what a run reads.
    pub(crate) fn note_edit(&mut self, facts: StepFacts) {
        self.program_changed |= facts.reach == Reach::Program;
    }

    /// Whether an edit changed what a run reads since this was last asked.
    pub(crate) const fn take_program_changed(&mut self) -> bool {
        mem::replace(&mut self.program_changed, false)
    }
}

#[cfg(test)]
mod tests;
