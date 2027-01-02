//! The undo history's whole vocabulary.
//!
//! # Decisions
//!
//! - **An intent and an undo step name their graph.** `GraphIntent` keeps its vocabulary and
//!   travels with a `GraphId`; a step writes one graph and its view, borrowed apart from the rest.

use scenarium::GraphId;
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::touched::Touched;
use crate::core::edit::step::change::Direction;
use crate::core::edit::step::graph_patch::GraphPatch;
use crate::core::edit::step::set_compound::SetCompound;
use crate::core::edit::step::set_compound_name::SetCompoundName;
use crate::core::edit::step::set_definition::SetDefinition;
use crate::core::edit::step::set_interface::SetInterface;
use crate::core::edit::step::set_side::SetSide;
use crate::core::edit::step_facts::StepFacts;

/// One self-contained entry of the undo history: an edit of one graph of the document and its
/// view, or of the set of graphs, a compound's definition or its interface.
///
/// Pane arrangement records nothing, so Ctrl+Z walks past a tab switch to the last edit that
/// changed a graph.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum UndoStep {
    Graph {
        graph: GraphId,
        patch: GraphPatch,
    },
    /// Boxed: a whole definition is several times the size of every other step.
    Compound(Box<SetCompound>),
    Interface(Box<SetInterface>),
    CompoundName(SetCompoundName),
    Side(SetSide),
    /// Boxed: two whole definitions.
    Definition(Box<SetDefinition>),
}

impl UndoStep {
    /// Write the "to" half to `document`: the initial commit, and redo.
    pub(crate) fn apply(&self, document: &mut Document) {
        self.write(document, Direction::Forward);
    }

    /// Write the "from" half to `document`, restoring the state before [`Self::apply`].
    pub(crate) fn revert(&self, document: &mut Document) {
        self.write(document, Direction::Backward);
    }

    fn write(&self, document: &mut Document, dir: Direction) {
        match self {
            Self::Graph { graph, patch } => patch.write(document, *graph, dir),
            Self::Compound(step) => step.write(document, dir),
            Self::Interface(step) => step.write(document, dir),
            Self::CompoundName(step) => step.write(document, dir),
            Self::Side(step) => step.write(document, dir),
            Self::Definition(step) => step.write(document, dir),
        }
    }

    pub(crate) fn is_noop(&self) -> bool {
        match self {
            Self::Graph { patch, .. } => patch.is_noop(),
            // A definition always comes or goes.
            Self::Compound(_) => false,
            Self::Interface(step) => step.is_noop(),
            Self::CompoundName(step) => step.is_noop(),
            Self::Side(step) => step.is_noop(),
            Self::Definition(step) => step.is_noop(),
        }
    }

    pub(crate) fn facts(&self) -> StepFacts {
        match self {
            Self::Graph { graph, patch } => StepFacts {
                reach: patch.reach(),
                touched: Touched::Graph(*graph),
            },
            Self::Compound(step) => step.facts(),
            Self::Interface(step) => step.facts(),
            Self::CompoundName(step) => step.facts(),
            Self::Side(step) => step.facts(),
            Self::Definition(step) => step.facts(),
        }
    }

    /// Fold `next`, a later edit of the same held gesture, into this step where both edit one
    /// graph: each thing keeps what it held before this step and takes what `next` leaves. `next`
    /// back where they do not.
    pub(crate) fn absorb(&mut self, next: Self) -> Result<(), Self> {
        let Self::Graph { graph, patch } = self else {
            return Err(next);
        };
        match next {
            Self::Graph {
                graph: later,
                patch: next,
            } if *graph == later => {
                patch.absorb(next);
                Ok(())
            }
            next => Err(next),
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::core::document::Document;
    use crate::core::edit::step::undo_step::UndoStep;

    impl UndoStep {
        /// Revert `steps` from the last to the first, as an undo of the entry they make does.
        pub(crate) fn revert_all(steps: &[Self], document: &mut Document) {
            for step in steps.iter().rev() {
                step.revert(document);
            }
        }
    }
}
