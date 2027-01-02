//! [`StepFacts`]: what a step changed of the document.

use std::ops::BitOrAssign;

use crate::core::document::touched::Touched;

/// How far an edit reaches, each level with all that those before it change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reach {
    /// A selection or a stacking, which is not worth a save prompt on exit.
    #[default]
    Navigation,
    /// Saved content no digest reads: a place, a tie, a route.
    Layout,
    /// What a compound's digest or its last share reads: a name, a side. It answers for a
    /// frontend's cached geometry too: all that sizes a node or places a port is part of it.
    Definition,
    /// What a compile reads: a node, a binding, a subscription, a disabled flag or cache mode, an
    /// interface or a definition. Run on Change reads this, not the content revision, which a drag
    /// moves every frame. Refused: a run on every revision, a compile each drag frame.
    Program,
}

/// What a step changes of the document, the same applied, undone or redone; those of a batch fold
/// with `|=`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StepFacts {
    pub(crate) reach: Reach,
    /// A step touches a graph, so [`Touched::Nothing`] says none landed.
    pub(crate) touched: Touched,
}

impl BitOrAssign for StepFacts {
    fn bitor_assign(&mut self, rhs: Self) {
        *self = Self {
            reach: self.reach.max(rhs.reach),
            touched: self.touched | rhs.touched,
        };
    }
}
