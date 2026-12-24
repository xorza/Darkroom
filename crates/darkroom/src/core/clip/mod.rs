//! [`Clip`]: a document fragment as the system clipboard carries it, text under a header line.
//!
//! - **Copy and paste go through the system clipboard as text**: RON under a header line, so a
//!   clip crosses documents and windows. Text with no header, or past [`MAX_BYTES`], is no clip
//!   and pastes nothing. Refused: a clipboard of the app's own, which no other window reads.
//! - **A clip that does not fit the document pastes nothing**, and the status bar names why. A
//!   clip is text from outside, so the paste lands on a copy of the document first, through the
//!   edit gate a widget's edit takes; a compound it carries comes in reconciled, a node it cannot
//!   hold kept as a ghost node. Refused: queueing it unchecked, which turns another build's clip
//!   into a crash; dropping the parts that do not fit, which pastes a graph its author never
//!   wired.
//! - **A pasted compound comes in by [`Entered`]'s rules**: one equal to the definition the
//!   document holds under its id is that definition, and one that differs comes in under a fresh
//!   id. Cost: a clip holds a constant's path as the document does.
//! - **A clip is checked where it is parsed**, and [`Clip::parse`] is the one way in: the order of
//!   its compounds is derived, its references are held. Refused: relying on the trial commit, which
//!   runs after the code that trusts them.

pub(crate) mod error;

use std::collections::BTreeSet;
use std::str;

use common::SerdeFormat;
use glam::Vec2;
use scenarium::{
    Compound, CompoundId, ConstValue, GraphId, GraphSet, Library, Manifest, NodeId, PathForm,
};
use serde::{Deserialize, Serialize};

use crate::core::clip::error::PasteError;
use crate::core::document::Document;
use crate::core::document::graph_view::GraphView;
use crate::core::document::item_id::ItemId;
use crate::core::edit::bring_in::{Carried, Entered};
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::fragment::Fragment;
use crate::core::edit::graph_intent::incoming_wires::IncomingWires;
use crate::core::edit::plan::Plan;

pub(crate) const HEADER: &str = "darkroom clip 3";

/// How far from where its nodes were copied a paste lands them, so a paste into the same graph
/// does not hide the original.
pub(crate) const PASTE_OFFSET: Vec2 = Vec2::new(32.0, 32.0);

/// The most text a clip is read from.
pub(crate) const MAX_BYTES: usize = 16 << 20;

/// A fragment and each compound it places, however deep, with the manifest of what each
/// func they name declared in the build that copied, so a paste into a build that lacks one keeps
/// a ghost node that says what it was.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clip {
    fragment: Fragment,
    compounds: Vec<ClipCompound>,
    manifest: Manifest,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipCompound {
    id: CompoundId,
    compound: Compound,
    view: GraphView,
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
        let compounds: Vec<ClipCompound> = order
            .into_iter()
            .map(|id| ClipCompound {
                id,
                compound: document
                    .graphs
                    .compound(id)
                    .expect("a copied instance places a held compound")
                    .into(),
                view: document.view(GraphId::Compound(id)).clone(),
            })
            .collect();
        let mut carried = GraphSet::default();
        for clip in &compounds {
            carried.insert_compound(clip.id, clip.compound.clone());
        }
        Some(Self {
            fragment,
            manifest: carried.manifest(library),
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

    /// Plan pasting this clip into `graph`, its nodes `offset` from where they were copied, under
    /// fresh ids. Each compound it carries comes in by [`Entered`]'s rules. A clip that does not
    /// fit the document is refused here, on a copy of the document: an edit the gate takes as
    /// malformed is the clip's fault, not a widget's bug, which panics. A copy per paste, a
    /// click's cost.
    pub(crate) fn paste(
        self,
        document: &Document,
        graph: GraphId,
        library: &Library,
        offset: Vec2,
    ) -> Result<Plan, PasteError> {
        let Self {
            mut fragment,
            compounds,
            manifest,
        } = self;
        let carried = compounds
            .into_iter()
            .map(|clip| Carried {
                id: clip.id,
                compound: clip.compound,
                view: clip.view,
                library: None,
                locked: false,
            })
            .collect();
        let brought =
            Entered::parse(carried, library, &manifest).bring_into(document, fragment.placed());
        fragment.repoint(|id| brought.id(id));
        let fragment = fragment.remap(|| NodeId::unique().as_u128()).fragment;
        let mut plan = Plan::default();
        for compound in brought.compounds {
            plan.compound(CompoundIntent::Add(Box::new(compound)));
        }
        plan.graph(graph, fragment.into_intents(offset));
        let mut trial = document.clone();
        plan.clone()
            .commit(&mut trial, library, &mut Vec::new())
            .map_err(PasteError)?;
        debug_assert!(
            trial.graphs.validate_with(library).is_ok(),
            "a paste of gate-checked edits and reconciled definitions holds the load contract: {:?}",
            trial.graphs.validate_with(library)
        );
        Ok(plan)
    }
}

#[cfg(test)]
mod tests;
