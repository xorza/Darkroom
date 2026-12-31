//! The frame's pending requests: everything a UI surface asked for, in the order it asked.

use std::collections::VecDeque;
use std::mem;

use common::ErrorChain;

use crate::core::edit::document_queue::DocumentQueue;
use crate::core::open_document::edit_report::EditReport;
use crate::gui::frame::app_command::AppCommand;

/// A frame's requests, in the order they were raised.
///
/// A surface pushes and moves on, on one queue per taker, and picks it by what it asks for, never by
/// where it sits. Nothing is dropped or reordered within a queue. Across the two there is no order to
/// keep.
#[derive(Debug, Default)]
pub(crate) struct Requests {
    /// What is asked of the open document, drained as each stage of an update ends.
    pub(crate) document: DocumentQueue,
    /// What is asked of the shell, which `App` runs after each action, as each needs `&mut App`, a
    /// blocking dialog, or both.
    app: VecDeque<AppCommand>,
    landed: LandedEdits,
}

/// What landed since [`Requests::take_landed`] last asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LandedEdits {
    /// An edit landed with nothing of its batch refused, which answers a warning about an earlier
    /// one.
    pub(crate) edit: bool,
    /// An edit changed what a run reads.
    pub(crate) program: bool,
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

    pub(crate) fn land(&mut self, report: EditReport) {
        self.note_landed(report);
        let facts = report.facts;
        if let Some(refusal) = report.refused {
            self.push_app(AppCommand::Warn(ErrorChain::new(&refusal).to_string()));
        }
        if facts.dropped > 0 {
            self.push_app(AppCommand::Warn(format!(
                "the interface edit took out {} binding(s) its ports no longer hold",
                facts.dropped
            )));
        }
        if facts.ghosted > 0 {
            self.push_app(AppCommand::Warn(format!(
                "the update kept {} binding(s) its ports no longer hold as ghosts",
                facts.ghosted
            )));
        }
        if facts.entered_ghosts > 0 {
            self.push_app(AppCommand::Warn(format!(
                "the definitions brought in hold {} node(s), wire(s) or value(s) kept as ghosts",
                facts.entered_ghosts
            )));
        }
    }

    /// Note what the edits of `report` changed, with no word to the person.
    pub(crate) const fn note_landed(&mut self, report: EditReport) {
        self.landed.program |= report.facts.program;
        self.landed.edit |= report.committed && report.refused.is_none();
    }

    pub(crate) const fn take_landed(&mut self) -> LandedEdits {
        mem::replace(
            &mut self.landed,
            LandedEdits {
                edit: false,
                program: false,
            },
        )
    }
}

#[cfg(test)]
mod tests;
