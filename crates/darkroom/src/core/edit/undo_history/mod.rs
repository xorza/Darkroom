//! Undo/redo history, each entry packed with bitcode in a buffer of its own.
//!
//! A `cursor` splits the applied entries (`entries[..cursor]`) from the undone ones
//! (`entries[cursor..]`), so undo/redo are a cursor step plus one deserialize. A fresh edit
//! discards the redoable tail, appends, and drops the oldest entries over the byte budget.
//!
//! A held gesture is the one entry not packed yet. Its frames fold into one decoded step in
//! place, packed once when the gesture is sealed: by the next edit, an undo or a redo. A gesture
//! that ends where it started records nothing.

use std::collections::VecDeque;
use std::mem;

use common::SerdeFormat;

use crate::core::document::Document;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::step::undo_step::UndoStep;
use crate::core::edit::step_facts::StepFacts;

/// The newest entry, while its gesture is still held: decoded, so each frame folds into it in
/// place. Its steps are what the gesture did in order, each frame after the first folding into the
/// last step where it can.
#[derive(Debug)]
struct OpenGesture {
    id: GestureId,
    steps: Vec<UndoStep>,
}

#[derive(Debug)]
pub(crate) struct UndoHistory {
    /// Oldest first, each its serialized steps.
    entries: VecDeque<Vec<u8>>,
    /// The sum of the entries' bytes.
    packed_bytes: usize,
    /// Boundary between applied (`entries[..cursor]`) and undone (`entries[cursor..]`) entries.
    cursor: usize,
    /// The held gesture's entry, applied and newer than every packed one.
    /// While it is open there is no undone tail: opening it discarded that.
    open: Option<OpenGesture>,
    /// The budget of `packed_bytes`. When a push overflows it the oldest entries are dropped; the
    /// just-pushed entry always survives, even when it alone exceeds the budget. Bounds history by
    /// memory rather than entry count, since one entry can dwarf many small ones.
    max_bytes: usize,
}

impl UndoHistory {
    /// Whether [`UndoHistory::redo`] would replay an entry; an open gesture leaves none.
    pub(crate) const fn can_redo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    /// Whether [`UndoHistory::undo`] would take an entry back: a packed one, or the open gesture
    /// unless sealing it would drop it.
    pub(crate) fn can_undo(&self) -> bool {
        self.cursor > 0
            || self
                .open
                .as_ref()
                .is_some_and(|open| open.steps.iter().any(|step| !step.is_noop()))
    }

    pub(crate) fn new(max_bytes: usize) -> Self {
        assert!(max_bytes > 0, "undo history needs a positive byte budget");
        Self {
            entries: VecDeque::new(),
            packed_bytes: 0,
            cursor: 0,
            open: None,
            max_bytes,
        }
    }

    /// Record a batch of just-applied steps as one undo entry and leave `steps` empty.
    /// `gesture` names the held gesture the batch is part of: its first batch opens the
    /// gesture's entry, and each step of a later one folds into the entry's last step where both
    /// edit one graph. Any other batch seals that entry first.
    pub(crate) fn push(&mut self, steps: &mut Vec<UndoStep>, gesture: Option<GestureId>) {
        if steps.is_empty() {
            return;
        }
        if let Some(id) = gesture {
            if let Some(open) = self.open.as_mut().filter(|open| open.id == id) {
                for step in steps.drain(..) {
                    let last = open.steps.last_mut().expect("a gesture opens with a step");
                    if let Err(step) = last.absorb(step) {
                        open.steps.push(step);
                    }
                }
            } else {
                self.seal();
                self.discard_redo();
                self.open = Some(OpenGesture {
                    id,
                    steps: mem::take(steps),
                });
            }
            return;
        }
        self.seal();
        self.discard_redo();
        self.pack(steps);
        steps.clear();
    }

    /// Take back the held `gesture`'s open entry and forget it, as Esc does: each step replays
    /// backwards, newest first, leaving not even an entry. What its steps changed; `None` where the
    /// open entry is not `gesture`'s, as an edit in between sealed it.
    pub(crate) fn withdraw(
        &mut self,
        gesture: GestureId,
        document: &mut Document,
    ) -> Option<StepFacts> {
        let open = self.open.take_if(|open| open.id == gesture)?;
        Some(revert_all(&open.steps, document))
    }

    /// Replay the last entry backwards. What its steps changed; `None` with nothing to undo.
    pub(crate) fn undo(&mut self, document: &mut Document) -> Option<StepFacts> {
        // The entry of a gesture is packed for the redo, and replayed from the steps at hand.
        let sealed = self.seal();
        self.cursor = self.cursor.checked_sub(1)?;
        let steps = sealed.unwrap_or_else(|| deserialize_steps(&self.entries[self.cursor]));
        Some(revert_all(&steps, document))
    }

    /// Replay the next entry forwards, the mirror of [`Self::undo`].
    pub(crate) fn redo(&mut self, document: &mut Document) -> Option<StepFacts> {
        self.seal();
        let steps = deserialize_steps(self.entries.get(self.cursor)?);
        self.cursor += 1;
        let mut facts = StepFacts::default();
        for step in &steps {
            step.apply(document);
            facts |= step.facts();
        }
        Some(facts)
    }

    /// Drop the redoable tail (`entries[cursor..]`).
    fn discard_redo(&mut self) {
        for entry in self.entries.drain(self.cursor..) {
            self.packed_bytes -= entry.len();
        }
    }

    /// Pack the open gesture's entry, if one is open, and give its steps: `None` where there is
    /// none, or where the gesture ended where it started, which records nothing.
    fn seal(&mut self) -> Option<Vec<UndoStep>> {
        let mut steps = self.open.take()?.steps;
        steps.retain(|step| !step.is_noop());
        if steps.is_empty() {
            return None;
        }
        self.pack(&steps);
        Some(steps)
    }

    /// Append `steps` as the newest applied entry, then drop the oldest over the budget.
    fn pack(&mut self, steps: &[UndoStep]) {
        debug_assert!(
            !steps.is_empty(),
            "undo history should not store empty step batches"
        );
        debug_assert!(!self.can_redo(), "a push follows a discarded tail");
        let entry = SerdeFormat::Bitcode
            .serialize(steps)
            .expect("bitcode serialize of in-memory undo steps is infallible");
        self.packed_bytes += entry.len();
        self.entries.push_back(entry);
        while self.entries.len() > 1 && self.packed_bytes > self.max_bytes {
            let dropped = self.entries.pop_front().expect("counted above");
            self.packed_bytes -= dropped.len();
        }
        self.cursor = self.entries.len();
    }
}

/// Revert `steps` from the last to the first, and fold what they changed.
fn revert_all(steps: &[UndoStep], document: &mut Document) -> StepFacts {
    let mut facts = StepFacts::default();
    for step in steps.iter().rev() {
        step.revert(document);
        facts |= step.facts();
    }
    facts
}

fn deserialize_steps(bytes: &[u8]) -> Vec<UndoStep> {
    SerdeFormat::Bitcode.deserialize(bytes).unwrap()
}

#[cfg(test)]
mod tests;
