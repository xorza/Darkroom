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
use crate::core::edit::error::{EditRefusal, IntentError};
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::landing::Landing;

/// Edits that hold only together: a refusal of one leaves the document as it was before the first.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    edits: Vec<PlannedEdit>,
    /// What the files of the definitions it brings call their types, which the set learns
    /// ([`GraphSet::learn_type_names`](scenarium::GraphSet::learn_type_names)).
    type_names: TypeNames,
    /// How many ghosts its nodes came in with that they did not have where they were copied.
    ghosted: usize,
    /// Its edits come of a clip's text, so a malformed one is no bug of the editor's.
    from_clip: bool,
}

#[derive(Debug)]
enum PlannedEdit {
    Compound(CompoundIntent),
    Graph { graph: GraphId, intent: GraphIntent },
}

impl Plan {
    /// A plan whose edits come of a clip's text, for [`Self::commit`] to refuse one no widget could
    /// raise.
    pub(crate) fn from_clip() -> Self {
        Self {
            from_clip: true,
            ..Self::default()
        }
    }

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
        self.ghosted = brought.ghosted;
    }

    pub(crate) fn graph(&mut self, graph: GraphId, intents: impl IntoIterator<Item = GraphIntent>) {
        self.edits.extend(
            intents
                .into_iter()
                .map(|intent| PlannedEdit::Graph { graph, intent }),
        );
    }

    /// Whether it changes nothing.
    pub(crate) const fn is_empty(&self) -> bool {
        self.edits.is_empty() && self.type_names.is_empty()
    }

    /// Commit each edit in order into `landing`. On the first error `document` and `landing` are as
    /// they were and the error is returned.
    pub(crate) fn commit(
        self,
        document: &mut Document,
        library: &Library,
        landing: &mut Landing,
    ) -> Result<(), IntentError> {
        if self.is_empty() {
            return Ok(());
        }
        let before = document.clone();
        // A cache of what files said, outside the undo (`TypeNames`).
        document.graphs.learn_type_names(&self.type_names, library);
        let mark = landing.mark();
        let committed = self.edits.into_iter().try_for_each(|edit| match edit {
            PlannedEdit::Compound(intent) => intent.commit(document, library, landing),
            PlannedEdit::Graph { graph, intent } => {
                intent.commit(document, graph, library, landing)
            }
        });
        let Err(error) = committed else {
            landing.losses.entered_ghosts += self.ghosted;
            return Ok(());
        };
        *document = before;
        landing.take_back(mark);
        Err(match error {
            IntentError::Malformed(error) if self.from_clip => EditRefusal::Clip(error).into(),
            error => error,
        })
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
