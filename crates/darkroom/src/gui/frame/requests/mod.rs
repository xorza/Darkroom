//! The frame's pending requests: everything a UI surface asked for, in the order it asked.

use std::collections::VecDeque;
use std::mem;

use common::ErrorChain;
use palantir::DockOperation;
use scenarium::{CompoundId, GraphId, InstancePath, ProgramId};

use crate::core::document::tab_ref::TabRef;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::edit_facts::EditFacts;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::gui::frame::app_command::AppCommand;

/// A frame's requests, in the order they were raised.
///
/// A surface pushes and moves on; behind the push methods the tiers are stored apart, one queue
/// per taker ([`Self::document`] for the open document, [`Self::pop_app`] for the shell).
///
/// The document tier is a graph edit or a dock op; see
/// [`DocumentRequest`](crate::core::edit::document_request::DocumentRequest). The app tier is an
/// [`AppCommand`], left queued by the document's drain and taken by `App` in its next update,
/// as each needs `&mut App`, a blocking dialog, or both. A surface picks the tier by what it asks
/// for, never by where it sits: the menu bar raises all three.
///
/// Nothing is dropped or reordered within a tier. Across tiers there is no order to keep.
///
#[derive(Debug, Default)]
pub(crate) struct Requests {
    document: DocumentQueue,
    app: VecDeque<AppCommand>,
    /// Whether a document opened or an edit changed what a run reads since the last spend; Run on
    /// Change runs for it once a frame however many edits landed.
    run_owed: bool,
    /// Whether an edit landed whole since [`Self::take_edit_landed`] last asked.
    edit_landed: bool,
}

impl Requests {
    /// A fresh id for a gesture that starts now; see [`GestureId`].
    pub(crate) const fn open_gesture(&mut self) -> GestureId {
        self.document.open_gesture()
    }

    pub(crate) fn push_graph(&mut self, graph: GraphId, intent: GraphIntent) {
        self.document.push_graph(graph, intent);
    }

    /// Queue every edit `iter` yields, each on its own; see [`DocumentQueue::extend_graph`].
    pub(crate) fn extend_graph(
        &mut self,
        graph: GraphId,
        iter: impl IntoIterator<Item = GraphIntent>,
    ) {
        self.document.extend_graph(graph, iter);
    }

    /// Queue every edit of `graph` `iter` yields as part of the held `gesture`; see
    /// [`DocumentQueue::extend_graph_in`].
    pub(crate) fn extend_graph_in(
        &mut self,
        gesture: GestureId,
        graph: GraphId,
        iter: impl IntoIterator<Item = GraphIntent>,
    ) {
        self.document.extend_graph_in(gesture, graph, iter);
    }

    /// Queue the cancel of the held `gesture` on `graph`; see [`DocumentQueue::push_cancel`].
    pub(crate) fn push_cancel(
        &mut self,
        gesture: GestureId,
        graph: GraphId,
        otherwise: GraphIntent,
    ) {
        self.document.push_cancel(gesture, graph, otherwise);
    }

    /// Queue a mutation of the pane arrangement.
    pub(crate) fn push_view(&mut self, op: DockOperation<TabRef>) {
        self.document.push_view(op);
    }

    /// Queue an edit of the set of graphs.
    pub(crate) fn push_compound(&mut self, intent: CompoundIntent) {
        self.document.push_compound(intent);
    }

    /// Queue `plan`, edits that hold only together; see [`DocumentQueue::push_plan`].
    pub(crate) fn push_plan(&mut self, graph: GraphId, plan: Plan) {
        self.document.push_plan(graph, plan);
    }

    /// Queue bringing `tab` into view, where it is open or in its home.
    pub(crate) fn push_show(&mut self, tab: TabRef) {
        self.document.push_show(tab);
    }

    /// Queue showing `program_id` in the viewer that follows.
    pub(crate) fn push_view_node(&mut self, program_id: ProgramId) {
        self.document.push_view_node(program_id);
    }

    /// Queue the entry into `compound`'s pane, shown through `through`.
    pub(crate) fn push_enter(&mut self, compound: CompoundId, through: Option<InstancePath>) {
        self.document.push_enter(compound, through);
    }

    /// Queue a side effect for `App` to run in its update.
    pub(crate) fn push_app(&mut self, command: AppCommand) {
        self.app.push_back(command);
    }

    /// The document's tier, for its drain. The app tier stays queued for [`Self::pop_app`]: the
    /// document drains as each stage ends, and app commands come out in the update, where there is an
    /// `&mut App` to run them with.
    pub(crate) const fn document(&mut self) -> &mut DocumentQueue {
        &mut self.document
    }

    /// Take the next app-tier command, in the order raised. One at a time, as running a command
    /// needs `&mut App`, which owns the queue. A `VecDeque`, as `Vec::remove(0)` is O(n).
    pub(crate) fn pop_app(&mut self) -> Option<AppCommand> {
        self.app.pop_front()
    }

    pub(crate) fn land(&mut self, facts: EditFacts) {
        self.owe_after(facts);
        if let Some(refusal) = facts.refused {
            self.push_app(AppCommand::Warn(ErrorChain::new(&refusal).to_string()));
        }
        if facts.dropped > 0 {
            self.push_app(AppCommand::Warn(format!(
                "the interface edit took out {} binding(s) its ports no longer hold",
                facts.dropped
            )));
        }
        if facts.ghosted > 0 {
            self.push_app(AppCommand::Warn(format!(
                "the update kept {} binding(s) its ports no longer hold as ghosts",
                facts.ghosted
            )));
        }
        if facts.entered_ghosts > 0 {
            self.push_app(AppCommand::Warn(format!(
                "the definitions brought in hold {} node(s), wire(s) or value(s) kept as ghosts",
                facts.entered_ghosts
            )));
        }
    }

    /// Owe a run if the edit that reported `facts` changed what a run reads, and note that it landed.
    pub(crate) const fn owe_after(&mut self, facts: EditFacts) {
        self.run_owed |= facts.program;
        self.edit_landed |= facts.committed && facts.refused.is_none();
    }

    /// Take whether an edit landed with nothing of its batch refused, which answers a warning
    /// about an earlier one.
    pub(crate) const fn take_edit_landed(&mut self) -> bool {
        mem::replace(&mut self.edit_landed, false)
    }

    /// Owe a run for a document that opened, which On Change spends on its previews.
    pub(crate) const fn owe_run(&mut self) {
        self.run_owed = true;
    }

    /// Take the run owed: `true` once after a document opened or any number of edits that changed
    /// what a run reads.
    pub(crate) const fn take_run(&mut self) -> bool {
        mem::replace(&mut self.run_owed, false)
    }
}

#[cfg(test)]
mod tests;
