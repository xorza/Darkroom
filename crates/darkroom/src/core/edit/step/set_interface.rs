//! [`SetInterface`]: an edit of a compound's interface, with what it takes out of every view.

use scenarium::Interface;
use scenarium::{
    ChangeSide, CompoundId, GraphId, InputPort, InterfaceChange, Library, RefusedFate,
};
use serde::{Deserialize, Serialize};

use crate::core::document::Document;
use crate::core::document::touched::Touched;
use crate::core::document::wire_key::WireKey;
use crate::core::edit::landing::Losses;
use crate::core::edit::step::change::Direction;
use crate::core::edit::step::graph_draft::GraphDraft;
use crate::core::edit::step::graph_patch::GraphPatch;
use crate::core::edit::step_facts::{Reach, StepFacts};

/// An edit of one compound's interface: scenarium's [`InterfaceChange`], which holds both
/// interfaces and each binding the new one does not hold in any graph, and in each graph's view
/// the route of each wire it drops and each tie only those wires held. A wire it keeps as a
/// ghost keeps its route, as it is the same wire.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SetInterface {
    change: InterfaceChange,
    views: Vec<ViewPatch>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ViewPatch {
    graph: GraphId,
    /// Routes and ties alone: the wiring is the [`InterfaceChange`]'s.
    patch: GraphPatch,
}

impl SetInterface {
    /// Set compound `id`'s interface in `document` to `to`, planned against `library`, what it
    /// refuses dropped or kept as ghosts as `fate` says.
    ///
    /// # Panics
    /// If the document holds no compound `id`.
    pub(crate) fn plan(
        document: &Document,
        id: CompoundId,
        to: Interface,
        library: &Library,
        fate: RefusedFate,
    ) -> Self {
        let change = document.graphs.plan_interface(id, to, library, fate);
        let mut views = Vec::new();
        if fate == RefusedFate::Drop {
            for (graph, wiring) in change.graphs() {
                let mut draft = GraphDraft::new(document, graph);
                for wire in WireKey::of_ghosts(wiring.refused()) {
                    draft.end_route(wire);
                }
                let patch = draft.finish();
                if !patch.is_noop() {
                    views.push(ViewPatch { graph, patch });
                }
            }
        }
        Self { change, views }
    }

    /// Each input that holds a wire the new interface refuses, with its graph.
    pub(crate) fn refused_inputs(&self) -> impl Iterator<Item = (GraphId, InputPort)> + '_ {
        self.change.graphs().flat_map(|(graph, wiring)| {
            let wires = wiring.refused().wires();
            wires.map(move |(input, _)| (graph, input))
        })
    }

    pub(crate) fn is_noop(&self) -> bool {
        self.change.before() == self.change.after()
    }

    pub(super) fn write(&self, document: &mut Document, dir: Direction) {
        let side = match dir {
            Direction::Forward => ChangeSide::After,
            Direction::Backward => ChangeSide::Before,
        };
        document.graphs.write_interface(&self.change, side);
        for view in &self.views {
            view.patch.write(document, view.graph, dir);
        }
    }

    /// The ports of every instance and both boundary nodes change, in every graph that places one.
    pub(super) const fn facts(&self) -> StepFacts {
        StepFacts {
            reach: Reach::Program,
            touched: Touched::Several,
        }
    }

    /// The bindings the new interface refuses. The ghosts an update makes in the compound's own
    /// graph go with it, as the library's definition takes its place next, so they are not counted.
    pub(crate) fn losses(&self) -> Losses {
        let replaced = match self.change.fate() {
            RefusedFate::Drop => None,
            RefusedFate::Ghost => Some(GraphId::Compound(self.change.id())),
        };
        let count = self
            .change
            .graphs()
            .filter(|(graph, _)| Some(*graph) != replaced)
            .map(|(_, wiring)| wiring.refused())
            .map(|refused| refused.bindings().len() + refused.subscriptions().len())
            .sum();
        match self.change.fate() {
            RefusedFate::Drop => Losses {
                dropped: count,
                ..Losses::default()
            },
            RefusedFate::Ghost => Losses {
                ghosted: count,
                ..Losses::default()
            },
        }
    }
}
