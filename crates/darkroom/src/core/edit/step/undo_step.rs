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
use crate::core::edit::edit_facts::EditFacts;
use crate::core::edit::step::change::Direction;
use crate::core::edit::step::graph_step::GraphStep;
use crate::core::edit::step::set_compound::SetCompound;
use crate::core::edit::step::set_compound_name::SetCompoundName;
use crate::core::edit::step::set_definition::SetDefinition;
use crate::core::edit::step::set_interface::SetInterface;
use crate::core::edit::step::set_side::SetSide;

/// One self-contained entry of the undo history: an edit of one graph of the document and its
/// view, or of the set of graphs, a compound's definition or its interface.
///
/// Pane arrangement records nothing, so Ctrl+Z walks past a tab switch to the last edit that
/// changed a graph.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum UndoStep {
    Graph {
        graph: GraphId,
        step: GraphStep,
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

    /// Apply this step to `document` and push it onto `steps`, unless it changes nothing.
    pub(crate) fn land(self, document: &mut Document, steps: &mut Vec<Self>) {
        if !self.is_noop() {
            self.apply(document);
            steps.push(self);
        }
    }

    /// Write the "from" half to `document`, restoring the state before [`Self::apply`].
    pub(crate) fn revert(&self, document: &mut Document) {
        self.write(document, Direction::Backward);
    }

    fn write(&self, document: &mut Document, dir: Direction) {
        match self {
            Self::Graph { graph, step } => step.kind().write(document, *graph, dir),
            Self::Compound(step) => step.write(document, dir),
            Self::Interface(step) => step.write(document, dir),
            Self::CompoundName(step) => step.write(document, dir),
            Self::Side(step) => step.write(document, dir),
            Self::Definition(step) => step.write(document, dir),
        }
    }

    pub(crate) fn is_noop(&self) -> bool {
        match self {
            Self::Graph { step, .. } => step.kind().is_noop(),
            // A definition always comes or goes.
            Self::Compound(_) => false,
            Self::Interface(step) => step.is_noop(),
            Self::CompoundName(step) => step.is_noop(),
            Self::Side(step) => step.is_noop(),
            Self::Definition(step) => step.is_noop(),
        }
    }

    pub(crate) fn dirties_document(&self) -> bool {
        match self {
            Self::Graph { step, .. } => step.kind().dirties_document(),
            Self::Compound(_)
            | Self::Interface(_)
            | Self::CompoundName(_)
            | Self::Side(_)
            | Self::Definition(_) => true,
        }
    }

    pub(crate) fn facts(&self) -> EditFacts {
        match self {
            Self::Graph { graph, step } => EditFacts {
                touched: Touched::Graph(*graph),
                ..step.kind().facts()
            },
            Self::Compound(step) => step.facts(),
            Self::Interface(step) => step.facts(),
            Self::CompoundName(step) => step.facts(),
            // A side holds no node and no port, but the copy's last share.
            Self::Side(_) => EditFacts {
                definition: true,
                ..EditFacts::NONE
            },
            Self::Definition(step) => step.facts(),
        }
    }

    /// Whether `next`, a later step of the same held gesture, is a frame of this one, which
    /// [`Self::absorb`] folds in: the same kind on the same graph.
    pub(crate) fn absorbs(&self, next: &Self) -> bool {
        match (self, next) {
            (
                Self::Graph { graph, step },
                Self::Graph {
                    graph: next_graph,
                    step: next,
                },
            ) => graph == next_graph && step.absorbs(next),
            _ => false,
        }
    }

    /// Fold `next`, a later frame of the same held gesture, into this step: keep this step's
    /// "from" half and adopt `next`'s "to" half.
    ///
    /// # Panics
    ///
    /// If the two are not frames of one gesture on one graph; a mismatch is the caller's bug.
    pub(crate) fn absorb(&mut self, next: &Self) {
        let (
            Self::Graph { graph, step },
            Self::Graph {
                graph: next_graph,
                step: next,
            },
        ) = (self, next)
        else {
            panic!("a gesture folds frames of one graph's edits");
        };
        assert_eq!(graph, next_graph, "a gesture folds frames of one graph");
        step.absorb(next);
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
