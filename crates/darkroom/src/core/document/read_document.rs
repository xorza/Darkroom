//! [`ReadDocument`]: a document as a file gave it, and the pane layout as a file holds it.
//!
//! - **The file holds palantir's `DockLayout` alone, loaded back with the main graph's tab pinned.**
//!   The pinned tab is the editor's, so no file can name another.
//! - **A pane layout that does not load is reset and reported**, as each other inconsistency a load
//!   can mend: how the panes were split must not keep a graph closed. Microsoft's Reactor docking
//!   likewise never throws on a load, logs the reason and leaves the app its default layout
//!   ([persistence](https://microsoft.github.io/microsoft-ui-reactor/main/reference/docking/persistence)).
//!   Cost: the next save writes the default over it. Refused: failing the decode.

use std::collections::{BTreeMap, BTreeSet};

use palantir::{DockError, DockLayout, DockState};
use scenarium::{CompoundId, GraphId, GraphSet, Library, Manifest, ProgramId};
use serde::{Deserialize, Serialize, Serializer};

use crate::core::document::compound_side::CompoundSide;
use crate::core::document::graph_view::GraphView;
use crate::core::document::reconciled::{DocumentRepair, Reconciled};
use crate::core::document::tab_ref::TabRef;
use crate::core::document::{Document, new_layout};

/// A document as a file gave it, before it is reconciled.
#[derive(Debug, Deserialize)]
#[serde(from = "SavedDocument")]
pub(crate) struct ReadDocument {
    pub(crate) document: Document,
    /// Why the layout the file holds is not the document's, which has a new one's.
    refused_layout: Option<DockError<TabRef>>,
}

/// A document's fields as the file holds them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedDocument {
    graphs: GraphSet,
    main_view: GraphView,
    sides: BTreeMap<CompoundId, CompoundSide>,
    layout: DockLayout<TabRef>,
    active: GraphId,
    active_preview: Option<ProgramId>,
    /// Written only where a node has one.
    #[serde(default)]
    auto_viewed: BTreeSet<ProgramId>,
}

impl ReadDocument {
    /// The document, made consistent with `library` and `manifest` by [`Document::reconcile`], and
    /// what that and its read changed.
    pub(crate) fn reconciled(
        self,
        library: &Library,
        manifest: &Manifest,
    ) -> (Document, Reconciled) {
        let Self {
            mut document,
            refused_layout,
        } = self;
        let mut reconciled = document.reconcile(library, manifest);
        if let Some(error) = refused_layout {
            reconciled
                .repairs
                .insert(0, DocumentRepair::LayoutReset { error });
        }
        (document, reconciled)
    }
}

impl From<SavedDocument> for ReadDocument {
    fn from(saved: SavedDocument) -> Self {
        let SavedDocument {
            graphs,
            main_view,
            sides,
            layout,
            active,
            active_preview,
            auto_viewed,
        } = saved;
        let (layout, refused_layout) = match DockState::load(layout, TabRef::Graph(GraphId::Main)) {
            Ok(layout) => (layout, None),
            Err(error) => (new_layout(), Some(error)),
        };
        Self {
            document: Document {
                graphs,
                main_view,
                sides,
                layout,
                active,
                active_preview,
                auto_viewed,
                filled: None,
            },
            refused_layout,
        }
    }
}

pub(super) fn serialize_layout<S: Serializer>(
    layout: &DockState<TabRef>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    layout.layout().serialize(serializer)
}
