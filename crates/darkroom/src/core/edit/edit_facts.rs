//! [`EditFacts`]: what a landed edit changed of the document's shape.

use std::ops::{BitOr, BitOrAssign};

use crate::core::document::touched::Touched;
use crate::core::edit::error::EditRefusal;

/// What an edit, its undo or its redo changed that a frontend lays its view out by. A move, a
/// reorder or a selection changes none of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditFacts {
    /// A step landed.
    pub(crate) committed: bool,
    pub(crate) node_set: bool,
    /// The last edit of the batch the document refused, for the status bar to name.
    pub(crate) refused: Option<EditRefusal>,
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

impl EditFacts {
    pub(crate) const NONE: Self = Self {
        committed: false,
        node_set: false,
        refused: None,
        dropped: 0,
        ghosted: 0,
        entered_ghosts: 0,
        touched: Touched::Nothing,
        program: false,
        definition: false,
    };
}

impl BitOr for EditFacts {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self {
            committed: self.committed || rhs.committed,
            node_set: self.node_set || rhs.node_set,
            refused: rhs.refused.or(self.refused),
            dropped: self.dropped + rhs.dropped,
            ghosted: self.ghosted + rhs.ghosted,
            entered_ghosts: self.entered_ghosts + rhs.entered_ghosts,
            touched: self.touched | rhs.touched,
            program: self.program || rhs.program,
            definition: self.definition || rhs.definition,
        }
    }
}

impl BitOrAssign for EditFacts {
    fn bitor_assign(&mut self, rhs: Self) {
        *self = *self | rhs;
    }
}
