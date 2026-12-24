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
    pub(crate) renamed: bool,
    pub(crate) binding_kind: bool,
    /// A node's declared ports changed: an interface edit, on each instance and boundary node.
    pub(crate) ports: bool,
    /// The last edit of the batch the document refused, for the status bar to name.
    pub(crate) refused: Option<EditRefusal>,
    /// How many bindings an interface edit took out, in every graph.
    pub(crate) dropped: usize,
    /// How many bindings an update kept as ghosts, in every graph.
    pub(crate) ghosted: usize,
    pub(crate) touched: Touched,
    /// What a compile reads changed: a node, a binding, a subscription, a disabled flag or cache
    /// mode, an interface or a definition. A move, a selection, a stacking, a tie and a name
    /// change none of it. Run on Change reads this, not the content revision, which a drag moves
    /// every frame. Refused: a run on every revision, a compile each drag frame.
    pub(crate) program: bool,
    /// What a compound's digest or its last share reads changed: what [`Self::program`] says, a
    /// name or a side. A move, a selection, a stacking and a tie change none of it.
    pub(crate) definition: bool,
}

impl EditFacts {
    pub(crate) const NONE: Self = Self {
        committed: false,
        node_set: false,
        renamed: false,
        binding_kind: false,
        ports: false,
        refused: None,
        dropped: 0,
        ghosted: 0,
        touched: Touched::Nothing,
        program: false,
        definition: false,
    };

    /// Whether this edit leaves a frontend's cached geometry behind. A new node has no cached
    /// port offsets, and a rename or a shown or hidden const editor changes a measured size; a
    /// move or a reorder changes neither, as a port center is `node.pos + cached offset`. A
    /// spurious relayout on a move is costly: a drag emits one step per gesture frame.
    pub(crate) const fn strands_geometry(self) -> bool {
        self.node_set || self.renamed || self.binding_kind || self.ports
    }
}

impl BitOr for EditFacts {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self {
            committed: self.committed || rhs.committed,
            node_set: self.node_set || rhs.node_set,
            renamed: self.renamed || rhs.renamed,
            binding_kind: self.binding_kind || rhs.binding_kind,
            ports: self.ports || rhs.ports,
            refused: rhs.refused.or(self.refused),
            dropped: self.dropped + rhs.dropped,
            ghosted: self.ghosted + rhs.ghosted,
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

#[cfg(test)]
mod tests {
    use crate::core::edit::edit_facts::EditFacts;

    #[test]
    fn each_shape_fact_strands_the_geometry() {
        for (facts, strands) in [
            (EditFacts::NONE, false),
            (
                EditFacts {
                    node_set: true,
                    ..EditFacts::NONE
                },
                true,
            ),
            (
                EditFacts {
                    renamed: true,
                    ..EditFacts::NONE
                },
                true,
            ),
            (
                EditFacts {
                    binding_kind: true,
                    ..EditFacts::NONE
                },
                true,
            ),
            (
                EditFacts {
                    ports: true,
                    ..EditFacts::NONE
                },
                true,
            ),
        ] {
            assert_eq!(facts.strands_geometry(), strands, "{facts:?}");
        }
    }
}
