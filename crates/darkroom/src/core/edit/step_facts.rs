//! [`StepFacts`]: what a step changed of the document.

use std::ops::BitOrAssign;

use crate::core::document::touched::Touched;

/// What a step changes of the document, the same applied, undone or redone; those of a batch fold
/// with `|=`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StepFacts {
    /// Saved content changed, as opposed to navigation (a selection, a stacking), which is not
    /// worth a save prompt on exit.
    pub(crate) saved: bool,
    /// A node came or went. It also sweeps the canvas's node caches, so a false one leaves a removed
    /// node's entries.
    pub(crate) node_set: bool,
    /// How many bindings an interface edit took out, in every graph.
    pub(crate) dropped: usize,
    /// How many bindings an update kept as ghosts, in every graph.
    pub(crate) ghosted: usize,
    /// How many nodes, bindings and subscriptions of the definitions a paste, a place or an update
    /// brought in entering made ghosts, not those their file held already.
    pub(crate) entered_ghosts: usize,
    pub(crate) touched: Touched,
    /// What a compile reads changed: a node, a binding, a subscription, a disabled flag or cache
    /// mode, an interface or a definition. A move, a selection, a stacking, a tie and a name
    /// change none of it. Run on Change reads this, not the content revision, which a drag moves
    /// every frame. Refused: a run on every revision, a compile each drag frame.
    pub(crate) program: bool,
    /// What a compound's digest or its last share reads changed: what [`Self::program`] says, a
    /// name or a side. A move, a selection, a stacking and a tie change none of it. It answers for
    /// a frontend's cached geometry too: all that sizes a node or places a port is part of it.
    pub(crate) definition: bool,
}

impl StepFacts {
    pub(crate) const NONE: Self = Self {
        saved: false,
        node_set: false,
        dropped: 0,
        ghosted: 0,
        entered_ghosts: 0,
        touched: Touched::Nothing,
        program: false,
        definition: false,
    };
}

impl BitOrAssign for StepFacts {
    fn bitor_assign(&mut self, rhs: Self) {
        *self = Self {
            saved: self.saved || rhs.saved,
            node_set: self.node_set || rhs.node_set,
            dropped: self.dropped + rhs.dropped,
            ghosted: self.ghosted + rhs.ghosted,
            entered_ghosts: self.entered_ghosts + rhs.entered_ghosts,
            touched: self.touched | rhs.touched,
            program: self.program || rhs.program,
            definition: self.definition || rhs.definition,
        };
    }
}
