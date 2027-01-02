//! [`CarriedSet`]: definitions on their way out of the document or file that holds them.
//!
//! - **One type holds what of a compound travels**: its definition, its view and its lock. A copy,
//!   a place from the library, an update, a publish, an export and a Make Unique each take it from
//!   here, and each says what it adds. Refused: a side built where each one leaves, where a mark
//!   one of them forgets is lost without a word.
//! - **Definitions travel with the manifest of what held them**, so what reads them knows each func
//!   and type this library lacks. They take the whole one: a name nothing asks for costs only its
//!   bytes, and only a clip writes those.

use std::collections::BTreeMap;

use scenarium::{Compound, CompoundId, GraphSet, Library, Manifest};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::compound_side::{CompoundSide, SideMarks};
use crate::core::document::graph_view::GraphView;

/// A definition as it leaves what holds it, under the id it has there.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Carried {
    pub(crate) id: CompoundId,
    pub(crate) compound: Compound,
    pub(crate) view: GraphView,
    pub(crate) locked: bool,
}

impl Carried {
    /// Compound `id` of `graphs`, as it stands, with its side of `sides`; one a file gave none is
    /// laid out anew.
    ///
    /// # Panics
    /// If `graphs` holds no compound `id`.
    pub(crate) fn of(
        graphs: &GraphSet,
        sides: &BTreeMap<CompoundId, CompoundSide>,
        id: CompoundId,
    ) -> Self {
        let compound: Compound = graphs
            .compound(id)
            .expect("a carried compound is in its set")
            .into();
        let side = sides.get(&id);
        Self {
            id,
            view: side.map_or_else(|| GraphView::new(&compound.graph), |side| side.view.clone()),
            compound,
            locked: side.is_some_and(|side| side.marks.locked),
        }
    }

    /// The definition and the side it starts with where it arrives: its view and its lock, shared
    /// with nothing and following nothing.
    pub(crate) fn into_parts(self) -> (Compound, CompoundSide) {
        let side = CompoundSide {
            view: self.view,
            through: None,
            marks: SideMarks {
                locked: self.locked,
                ..SideMarks::default()
            },
        };
        (self.compound, side)
    }
}

/// Definitions, each once, and the manifest of what held them.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CarriedSet {
    pub(crate) definitions: Vec<Carried>,
    pub(crate) manifest: Manifest,
}

impl CarriedSet {
    /// Each of `roots` that `document` holds and each compound it places, those first.
    pub(crate) fn of(
        document: &Document,
        roots: impl IntoIterator<Item = CompoundId>,
        library: &Library,
    ) -> Self {
        let manifest = document.graphs.manifest(library);
        Self::read(&document.graphs, &document.sides, manifest, roots)
    }

    /// [`Self::of`] for a file's graphs, sides and the manifest it was saved with.
    pub(crate) fn read(
        graphs: &GraphSet,
        sides: &BTreeMap<CompoundId, CompoundSide>,
        manifest: Manifest,
        roots: impl IntoIterator<Item = CompoundId>,
    ) -> Self {
        Self {
            definitions: graphs
                .placed_first(roots)
                .into_iter()
                .map(|id| Carried::of(graphs, sides, id))
                .collect(),
            manifest,
        }
    }
}
