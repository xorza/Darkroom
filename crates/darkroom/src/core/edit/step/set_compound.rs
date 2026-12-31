//! [`SetCompound`]: a compound's definition and its side coming into the document or leaving it.

use scenarium::{Compound, CompoundId, GraphId};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::graph_view::GraphView;
use crate::core::document::touched::Touched;
use crate::core::edit::step::change::Direction;
use crate::core::edit::step_facts::StepFacts;

/// A compound's whole entry, its definition and the side the editor keeps beside it, coming
/// into the document or leaving it. A removal holds only while no node places the compound:
/// the edit that removes the last instance comes first.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SetCompound {
    id: CompoundId,
    compound: Compound,
    side: CompoundSide,
    edit: EntryEdit,
    /// How many ghosts entering the document made of it; 0 for a removal.
    ghosted: usize,
}

/// Which way a [`SetCompound`] moves its compound when it applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum EntryEdit {
    Insertion,
    Removal,
}

impl EntryEdit {
    const fn puts_in(self, dir: Direction) -> bool {
        matches!(
            (self, dir),
            (Self::Insertion, Direction::Forward) | (Self::Removal, Direction::Backward)
        )
    }
}

impl SetCompound {
    /// Put `compound` into the document under `id`, with `side`, `ghosted` of what it held kept as
    /// ghosts.
    pub(crate) const fn insertion(
        id: CompoundId,
        compound: Compound,
        side: CompoundSide,
        ghosted: usize,
    ) -> Self {
        Self {
            id,
            compound,
            side,
            edit: EntryEdit::Insertion,
            ghosted,
        }
    }

    /// Take compound `id` out of `document`, which no node places.
    ///
    /// # Panics
    /// If the document holds no compound `id`.
    pub(crate) fn removal(document: &Document, id: CompoundId) -> Self {
        Self {
            id,
            compound: document
                .graphs
                .compound(id)
                .expect("a removed compound is in the set")
                .into(),
            side: document.sides[&id].clone(),
            edit: EntryEdit::Removal,
            ghosted: 0,
        }
    }

    pub(super) fn write(&self, document: &mut Document, dir: Direction) {
        if self.edit.puts_in(dir) {
            document.insert_compound(self.id, self.compound.clone(), self.side.clone());
        } else {
            let (compound, side) = document.remove_compound(self.id);
            // The camera is navigation, which moves and records no step.
            let viewport = self.side.view.viewport;
            let view = GraphView {
                viewport,
                ..side.view
            };
            debug_assert_eq!(
                (&compound, view == self.side.view),
                (&self.compound, true),
                "removal diverged from the step that recorded it"
            );
        }
    }

    /// What either half changes: a graph comes or goes, with every node of it.
    pub(super) const fn facts(&self) -> StepFacts {
        StepFacts {
            saved: true,
            node_set: true,
            entered_ghosts: self.ghosted,
            touched: Touched::Graph(GraphId::Compound(self.id)),
            program: true,
            definition: true,
            ..StepFacts::NONE
        }
    }
}
