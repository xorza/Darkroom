//! [`SetCompoundName`]: renaming one compound.

use scenarium::{CompoundId, GraphId};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::touched::Touched;
use crate::core::edit::step::change::{Change, Direction};
use crate::core::edit::step_facts::StepFacts;

/// A compound's name, before and after.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SetCompoundName {
    pub(crate) id: CompoundId,
    pub(crate) name: Change<String>,
}

impl SetCompoundName {
    pub(super) fn write(&self, document: &mut Document, dir: Direction) {
        let replaced = document
            .graphs
            .rename_compound(self.id, self.name.half(dir).clone());
        debug_assert_eq!(
            &replaced,
            self.name.half(dir.reversed()),
            "history replays a rename over the name it recorded"
        );
    }

    pub(super) fn is_noop(&self) -> bool {
        self.name.unchanged()
    }

    pub(super) const fn facts(&self) -> StepFacts {
        StepFacts {
            saved: true,
            touched: Touched::Graph(GraphId::Compound(self.id)),
            definition: true,
            ..StepFacts::NONE
        }
    }
}
