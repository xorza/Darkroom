//! [`Plan`]: edits that depend on each other, landed whole or not at all.
//!
//! # Decisions
//!
//! - **Edits that depend on each other are one plan, tried on a document that can be put back.**
//!   The clone costs one click, as a paste already pays, and no plan is raised per frame. Refused:
//!   asking each edit first whether it would land, which repeats every rule of the gate; undoing
//!   the steps already taken in reverse, as the tabs, `through`s and active preview a removal
//!   prunes are in no step.

use scenarium::{GraphId, Library, TypeNames};

use crate::core::document::Document;
use crate::core::edit::bring_in::BroughtIn;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::error::IntentError;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::step::undo_step::UndoStep;

/// Edits that hold only together: a refusal of one leaves the document as it was before the first.
#[derive(Clone, Debug, Default)]
pub(crate) struct Plan {
    edits: Vec<PlannedEdit>,
    /// What the files of the definitions it brings call their types, which the set learns
    /// ([`GraphSet::learn_type_names`](scenarium::GraphSet::learn_type_names)).
    type_names: TypeNames,
}

#[derive(Clone, Debug)]
enum PlannedEdit {
    Compound(CompoundIntent),
    Graph { graph: GraphId, intent: GraphIntent },
}

impl Plan {
    pub(crate) fn compound(&mut self, intent: CompoundIntent) {
        self.edits.push(PlannedEdit::Compound(intent));
    }

    /// Add each definition `brought` holds, and learn the names its file gave its types.
    pub(crate) fn bring(&mut self, brought: BroughtIn) {
        for new in brought.compounds {
            self.compound(CompoundIntent::Add(Box::new(new)));
        }
        debug_assert!(self.type_names.is_empty(), "a plan brings from one file");
        self.type_names = brought.type_names;
    }

    pub(crate) fn graph(&mut self, graph: GraphId, intents: impl IntoIterator<Item = GraphIntent>) {
        self.edits.extend(
            intents
                .into_iter()
                .map(|intent| PlannedEdit::Graph { graph, intent }),
        );
    }

    /// Commit each edit in order, pushing its steps onto `steps`. On the first error `document`
    /// and `steps` are as they were and the error is returned.
    pub(crate) fn commit(
        self,
        document: &mut Document,
        library: &Library,
        steps: &mut Vec<UndoStep>,
    ) -> Result<(), IntentError> {
        if self.edits.is_empty() && self.type_names.is_empty() {
            return Ok(());
        }
        let before = document.clone();
        // A cache of what files said, outside the undo (`TypeNames`).
        document.graphs.learn_type_names(&self.type_names, library);
        let committed = steps.len();
        let landed = self.edits.into_iter().try_for_each(|edit| match edit {
            PlannedEdit::Compound(intent) => intent.commit(document, library, steps),
            PlannedEdit::Graph { graph, intent } => intent.commit(document, graph, library, steps),
        });
        if landed.is_err() {
            *document = before;
            steps.truncate(committed);
        }
        landed
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use scenarium::GraphId;

    use crate::core::edit::compound_intent::CompoundIntent;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::edit::plan::{Plan, PlannedEdit};

    impl Plan {
        /// The graph edits it holds, in order, each with its graph.
        pub(crate) fn graph_edits(&self) -> impl Iterator<Item = (GraphId, &GraphIntent)> {
            self.edits.iter().filter_map(|edit| match edit {
                PlannedEdit::Compound(_) => None,
                PlannedEdit::Graph { graph, intent } => Some((*graph, intent)),
            })
        }

        pub(crate) fn compound_edits(&self) -> impl Iterator<Item = &CompoundIntent> {
            self.edits.iter().filter_map(|edit| match edit {
                PlannedEdit::Compound(intent) => Some(intent),
                PlannedEdit::Graph { .. } => None,
            })
        }
    }
}
