//! The group drag: whichever selected node or tie the pointer latched drags its whole group
//! alongside it, one `GraphIntent::MoveSelection` a step, all folding into one undo entry.

use std::collections::BTreeSet;
use std::rc::Rc;

use glam::Vec2;
use scenarium::{GraphId, NodeId};

use crate::core::document::graph_view::GraphView;
use crate::core::document::item_id::ItemId;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::gui::graph_ctx::GraphCtx;

/// One group drag: what was grabbed, the undo gesture every step folds into, and the world point
/// the press went down on.
///
/// Every committed position is its start plus the way from the pressed place to the pointer, both in
/// world units, not a running integration: a dropped frame cannot drift, and a camera that pans or
/// zooms under the drag leaves the item under the pointer. As React Flow's
/// [`XYDrag`](https://github.com/xyflow/xyflow/blob/main/packages/system/src/xydrag/XYDrag.ts)
/// measures one.
#[derive(Debug)]
pub(crate) struct GroupDrag {
    grab: Grab,
    gesture: GestureId,
    pressed_at: Vec2,
}

/// What a press grabbed: the node or tie, and every item moving with it.
#[derive(Debug)]
pub(crate) struct Grab {
    /// The item the pointer grabbed, whose removal ends the drag.
    pub(crate) item: ItemId,
    /// Every item moving with this drag, at its position at latch: the whole selection when the
    /// grabbed node was already selected, else just it, plus the ties inside the moving nodes
    /// ([`with_inner_ties`]). Shared with each step's intent, so a step copies no list.
    pub(crate) members: Rc<[DragStart]>,
}

/// What a press latches: what it grabbed, and the edits that land with it in the drag's one undo
/// gesture, so Esc and a Ctrl+Z take them back with the move.
#[derive(Debug)]
pub(crate) struct GrabStart {
    pub(crate) grab: Grab,
    pub(crate) joined: Vec<GraphIntent>,
}

impl GroupDrag {
    /// Starts the gesture on what `start` grabbed, pressed at the world point `pressed_at`.
    pub(crate) fn start(
        start: GrabStart,
        pressed_at: Vec2,
        graph: GraphId,
        out: &mut DocumentQueue,
    ) -> Self {
        let GrabStart { grab, joined } = start;
        let gesture = out.open_gesture();
        out.extend_graph_in(gesture, graph, joined);
        Self {
            grab,
            gesture,
            pressed_at,
        }
    }

    pub(crate) const fn item(&self) -> ItemId {
        self.grab.item
    }

    /// Moves the group to the pointer at the world point `at`.
    pub(crate) fn step(&self, at: Vec2, graph: GraphId, out: &mut DocumentQueue) {
        out.extend_graph_in(self.gesture, graph, [self.moved(at - self.pressed_at)]);
    }

    /// Takes the drag back, as Esc does: `crates/darkroom/AGENTS.md`, "Undo", "A held gesture is
    /// one entry, and Esc takes it back whole". The gesture's open entry goes back, a joined spawn
    /// too; where an edit in between sealed the steps before it, the members go back to where the
    /// drag latched them.
    pub(crate) fn cancel(self, graph: GraphId, out: &mut DocumentQueue) {
        out.push_cancel(self.gesture, graph, self.moved(Vec2::ZERO));
    }

    /// Every member at its start plus `offset`.
    fn moved(&self, offset: Vec2) -> GraphIntent {
        GraphIntent::MoveSelection {
            members: Rc::clone(&self.grab.members),
            offset,
        }
    }
}

/// The group drag of `item`: with the selection when the item is in it, else alone, selected, with
/// the ties inside a node. `None` for one the graph does not hold.
pub(crate) fn grab(graph_ctx: GraphCtx<'_>, item: ItemId) -> Option<GrabStart> {
    let view = graph_ctx.view();
    let pos = match item {
        ItemId::Node(node) => view.node_placements.get(&node)?.pos,
        ItemId::Tie(tie) => view.ties.get(&tie)?.pos,
    };
    let (members, joined) = if graph_ctx.is_selected(item) {
        (selected_group(graph_ctx), Vec::new())
    } else {
        let selects = GraphIntent::click(ClickMode::Replace, graph_ctx.selected(), item);
        (
            with_inner_ties(view, vec![DragStart { item, pos }]),
            selects.collect(),
        )
    };
    Some(GrabStart {
        grab: Grab { item, members },
        joined,
    })
}

/// The selection's members at their current positions, with the ties inside its nodes:
/// what moves with a drag that grabbed an already-selected member.
fn selected_group(graph_ctx: GraphCtx<'_>) -> Rc<[DragStart]> {
    let view = graph_ctx.view();
    let nodes = view
        .node_placements
        .iter()
        .filter(|(node, _)| graph_ctx.is_selected(ItemId::Node(**node)))
        .map(|(node, placed)| DragStart {
            item: ItemId::Node(*node),
            pos: placed.pos,
        });
    let ties = view
        .ties
        .iter()
        .filter(|(tie, _)| graph_ctx.is_selected(ItemId::Tie(**tie)))
        .map(|(tie, placed)| DragStart {
            item: ItemId::Tie(*tie),
            pos: placed.pos,
        });
    with_inner_ties(view, nodes.chain(ties).collect())
}

/// `members`, and after them each tie whose every wire has both end nodes among the member nodes,
/// at its current position. `crates/darkroom/AGENTS.md`, "Wire ties", "A node set takes the ties
/// inside it", holds the decision.
pub(crate) fn with_inner_ties(view: &GraphView, mut members: Vec<DragStart>) -> Rc<[DragStart]> {
    let nodes: BTreeSet<NodeId> = members
        .iter()
        .filter_map(|member| member.item.node())
        .collect();
    for tie in view.ties_within(|node_id| nodes.contains(&node_id)) {
        let item = ItemId::Tie(tie);
        if !members.iter().any(|member| member.item == item) {
            members.push(DragStart {
                item,
                pos: view.ties[&tie].pos,
            });
        }
    }
    members.into()
}

#[cfg(test)]
mod tests;
