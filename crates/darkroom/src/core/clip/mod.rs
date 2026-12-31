//! [`Clip`]: a document fragment as the system clipboard carries it, text under a header line.
//!
//! - **Copy and paste go through the system clipboard as text**: RON under a header line, so a
//!   clip crosses documents and windows. Text with no header, or past [`MAX_BYTES`], is no clip
//!   and pastes nothing. Refused: a clipboard of the app's own, which no other window reads.
//! - **A clip that does not fit the document pastes nothing**, and a note says why. A
//!   clip is text from outside, so the paste lands on a copy of the document first, through the
//!   edit gate a widget's edit takes; a compound it carries comes in reconciled, a node it cannot
//!   hold kept as a ghost node. Refused: queueing it unchecked, which turns another build's clip
//!   into a crash; dropping the parts that do not fit, which pastes a graph its author never
//!   wired.
//! - **A pasted compound comes in by [`Entered`]'s rules**: one equal to the definition the
//!   document holds under its id is that definition, and one that differs comes in under a fresh
//!   id. Cost: a clip holds a constant's path as the document does.
//! - **A paste is centered on the place it is asked at**, and steps by [`DUPLICATE_OFFSET`] while a
//!   node already stands at exactly a place it takes, so a second paste does not hide the first. As
//!   Blender puts the center of the copied nodes' bounds at the cursor
//!   ([`clipboard.cc`](https://github.com/blender/blender/blob/main/source/blender/editors/space_node/clipboard.cc)).
//!   Refused: a fixed offset from where the nodes were copied, which lands out of view in another
//!   graph; that place, and the view's center when it is out of view, as
//!   [Figma](https://help.figma.com/hc/en-us/articles/4409078832791) has it, two rules with an "in
//!   view" to define. Cost: a paste does not land beside its original; Duplicate does.
//! - **A clip is checked where it is parsed**, and [`Clip::parse`] is the one way in: the order of
//!   its compounds is derived, its references are held. Refused: relying on the trial commit, which
//!   runs after the code that trusts them.

pub(crate) mod error;

use std::collections::BTreeSet;
use std::str;

use common::SerdeFormat;
use glam::Vec2;
use scenarium::{CompoundId, ConstValue, GraphId, GraphSet, Library, Manifest, NodeId, PathForm};
use serde::{Deserialize, Serialize};

use crate::core::clip::error::PasteError;
use crate::core::document::Document;
use crate::core::document::graph_view::GraphView;
use crate::core::document::item_id::ItemId;
use crate::core::edit::bring_in::{Carried, CarriedFrom, Entered};
use crate::core::edit::fragment::Fragment;
use crate::core::edit::graph_intent::DUPLICATE_OFFSET;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::plan::Plan;

pub(crate) const HEADER: &str = "darkroom clip 4";

/// The most text a clip is read from.
pub(crate) const MAX_BYTES: usize = 16 << 20;

/// A fragment and each compound it places, however deep, with the manifest of what each func they
/// name declared in the build that copied and what its document called each type, so a paste into a
/// build that lacks one keeps a ghost node that says what it was and shows the type by its name.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clip {
    fragment: Fragment,
    compounds: Vec<Carried>,
    manifest: Manifest,
}

impl Clip {
    /// The graph nodes of `selection` in `graph`, with each compound they place, however deep;
    /// `None` for a selection of no graph node. A wire from outside the selection stays behind,
    /// as it names a node the paste's graph may not hold.
    pub(crate) fn copy(
        document: &Document,
        graph: GraphId,
        library: &Library,
        selection: &BTreeSet<ItemId>,
    ) -> Option<Self> {
        let fragment = Fragment::capture(document, graph, library, selection, IncomingWires::Drop);
        fragment.node_ids().next()?;
        let mut order: Vec<CompoundId> = Vec::new();
        for id in fragment.placed() {
            for placed in document.graphs.placed_first(id) {
                if !order.contains(&placed) {
                    order.push(placed);
                }
            }
        }
        let compounds: Vec<Carried> = order
            .into_iter()
            .map(|id| Carried::of(&document.graphs, &document.sides, id))
            .collect();
        let mut carried = GraphSet::default();
        for definition in &compounds {
            carried.insert_compound(definition.id, definition.compound.clone());
        }
        // The document's names, as the fragment's own ghosts name types too.
        let types = document.graphs.manifest(library).types().clone();
        Some(Self {
            fragment,
            manifest: carried.manifest(library).with_types(types),
            compounds,
        })
    }

    /// The nodes and ties of the document it was copied from that it holds.
    pub(crate) fn items(&self) -> BTreeSet<ItemId> {
        self.fragment.items()
    }

    pub(crate) fn to_text(&self) -> String {
        let ron = SerdeFormat::Ron
            .serialize(self)
            .expect("a clip of a document's parts serializes");
        let mut text = String::with_capacity(HEADER.len() + 1 + ron.len());
        text.push_str(HEADER);
        text.push('\n');
        text.push_str(str::from_utf8(&ron).expect("RON is text"));
        text
    }

    /// The clip `text` holds, or `None` for text that is no clip: one no copy makes, as
    /// [`Self::is_whole`] says.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_BYTES {
            return None;
        }
        let body = text.strip_prefix(HEADER)?.strip_prefix('\n')?;
        let clip: Self = SerdeFormat::Ron.deserialize(body.as_bytes()).ok()?;
        clip.is_whole().then_some(clip)
    }

    /// Whether the clip holds what the code after a parse trusts: each compound under an id of its
    /// own, each route through ties of the fragment, and no path that needs a folder to read it
    /// against, as a document in memory holds none.
    fn is_whole(&self) -> bool {
        let mut ids = BTreeSet::new();
        let inside = self
            .compounds
            .iter()
            .flat_map(|clip| clip.compound.graph.constants().map(|(_, value)| value));
        let defaults = self
            .compounds
            .iter()
            .flat_map(|clip| clip.compound.decl.interface.inputs())
            .filter_map(|input| input.default_value.as_ref());
        let mut paths = self
            .fragment
            .constants()
            .chain(inside)
            .chain(defaults)
            .filter_map(ConstValue::as_fs_paths)
            .flatten();
        self.fragment.is_whole()
            && self
                .compounds
                .iter()
                .all(|clip| !clip.id.is_nil() && ids.insert(clip.id))
            && paths.all(|path| PathForm::of(path) != PathForm::Relative)
    }

    /// Plan pasting this clip into `graph`, its nodes centered on `at` ([`Self::landing`]), under
    /// fresh ids. Each compound it carries comes in by [`Entered`]'s rules. A clip that does not
    /// fit the document is refused here, on a copy of the document: an edit the gate takes as
    /// malformed is the clip's fault, not a widget's bug, which panics. A copy per paste, a
    /// click's cost.
    pub(crate) fn paste(
        self,
        document: &Document,
        graph: GraphId,
        library: &Library,
        at: Vec2,
    ) -> Result<Plan, PasteError> {
        let offset = self.landing(document.view(graph), at);
        let Self {
            mut fragment,
            compounds,
            manifest,
        } = self;
        let brought = Entered::parse(compounds, CarriedFrom::Clip, library, &manifest)
            .bring_into(document, fragment.placed());
        fragment.repoint(|id| brought.id(id));
        let fragment = fragment.remap(|| NodeId::unique().as_u128()).fragment;
        let mut plan = Plan::default();
        plan.bring(brought);
        plan.graph(graph, fragment.into_intents(offset));
        let mut trial = document.clone();
        plan.clone().commit(&mut trial, library, &mut Vec::new())?;
        debug_assert!(
            trial.graphs.validate_with(library).is_ok(),
            "a paste of gate-checked edits and reconciled definitions holds the load contract: {:?}",
            trial.graphs.validate_with(library)
        );
        Ok(plan)
    }

    /// How far from where they were copied its nodes land in the graph `view` shows: the center of
    /// their places at `at`, then a [`DUPLICATE_OFFSET`] further while a node stands at exactly a
    /// place one of them takes, one step at most for each node the view places.
    fn landing(&self, view: &GraphView, at: Vec2) -> Vec2 {
        let poss = || self.fragment.poss();
        let min = poss().fold(Vec2::INFINITY, Vec2::min);
        let max = poss().fold(Vec2::NEG_INFINITY, Vec2::max);
        let mut offset = at - (min + max) * 0.5;
        let held = || view.node_placements.values();
        for _ in held() {
            if !poss().any(|pos| held().any(|placed| placed.pos == pos + offset)) {
                break;
            }
            offset += DUPLICATE_OFFSET;
        }
        offset
    }
}

#[cfg(test)]
mod tests;
