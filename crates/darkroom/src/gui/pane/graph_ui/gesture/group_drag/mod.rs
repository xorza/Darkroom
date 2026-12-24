//! The group drag: whichever selected node or tie the pointer latched drags its whole group
//! alongside it, one `GraphIntent::MoveSelection` per frame, all folding into one undo entry.
//!
//! The caller hit-tests what got grabbed and hands it to [`GroupDrag::latch`]; the rest lives in
//! [`GroupDrag::input`].

use std::collections::BTreeSet;
use std::rc::Rc;

use glam::Vec2;
use palantir::{Ui, WidgetId};
use scenarium::NodeId;

use crate::core::document::graph_view::GraphView;
use crate::core::document::item_id::ItemId;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::unsettled_ctx::UnsettledCtx;

/// One in-flight group drag, or none.
///
/// Every committed position is its start plus the way from the pressed place to the pointer, both in
/// world units, not a running integration: a dropped frame cannot drift, and a camera that pans or
/// zooms under the drag leaves the item under the pointer. As React Flow's
/// [`XYDrag`](https://github.com/xyflow/xyflow/blob/main/packages/system/src/xydrag/XYDrag.ts)
/// measures one.
#[derive(Default, Debug)]
pub(crate) struct GroupDrag {
    anchor: Option<Anchor>,
}

/// What a press grabbed: the node or tie, every item moving with it, and the widget whose drag
/// drives them.
#[derive(Debug)]
pub(crate) struct Grab {
    /// The item the pointer grabbed, which [`GroupDrag::input`] checks against the view.
    pub(crate) item: ItemId,
    /// The item whose widget [`Self::handle`] is; the canvas records it while the drag holds.
    pub(crate) held_by: ItemId,
    /// Every item moving with this drag, at its position at latch: the whole selection when the
    /// grabbed node was already selected, else just it, plus the ties inside the moving nodes
    /// ([`with_inner_ties`]). Shared with each frame's intent, so a frame copies no list.
    pub(crate) members: Rc<[DragStart]>,
    /// The widget whose press holds the gesture, captured at latch so later frames need not know
    /// which of the caller's grab targets started it.
    pub(crate) handle: WidgetId,
}

/// What a press latches: what it grabbed, and the edits that land with it in the drag's one undo
/// gesture, so Esc and a Ctrl+Z take them back with the move.
#[derive(Debug)]
pub(crate) struct GrabStart {
    pub(crate) grab: Grab,
    pub(crate) joined: Vec<GraphIntent>,
}

/// The latched drag: what was grabbed, the undo gesture every frame folds into, and the world point
/// the press went down on.
#[derive(Debug)]
struct Anchor {
    grab: Grab,
    gesture: GestureId,
    pressed_at: Vec2,
}

impl GroupDrag {
    /// Drops any latched drag on the tab-switch reset, which would otherwise resume on return.
    pub(crate) fn reset(&mut self) {
        self.anchor = None;
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.anchor.is_some()
    }

    pub(crate) fn held_by(&self) -> Option<ItemId> {
        self.anchor.as_ref().map(|anchor| anchor.grab.held_by)
    }

    /// Starts (or replaces) the gesture on what `start` grabbed, and moves it to where the pointer
    /// has travelled, as a latch is past the drag threshold, so a frame with no later input still
    /// shows the move.
    pub(crate) fn latch(
        &mut self,
        start: GrabStart,
        graph_ctx: GraphCtx<'_>,
        ui: &Ui,
        out: &mut Requests,
    ) {
        let GrabStart { grab, joined } = start;
        let graph = graph_ctx.graph();
        // The press and its travel are the last record's, whose camera is the stored one.
        let recorded = graph_ctx.view().viewport.landed(ui.display());
        let (Some(pointer), Some(travel)) = (
            canvas::world_pointer(ui, graph, recorded),
            ui.response_for(grab.handle).left.drag.delta(),
        ) else {
            return;
        };
        let gesture = out.open_gesture();
        out.extend_graph_in(gesture, graph, joined);
        let anchor = Anchor {
            grab,
            gesture,
            pressed_at: pointer - travel,
        };
        if let Some(offset) = anchor.offset(ui, graph_ctx) {
            out.extend_graph_in(gesture, graph, [anchor.frame(offset)]);
        }
        self.anchor = Some(anchor);
    }

    /// Advances one frame, pushing `GraphIntent::MoveSelection` while the drag is held.
    ///
    /// A cancelling Esc takes the drag's undo entry back whole and ends the drag, recording
    /// nothing. `crates/darkroom/AGENTS.md`, "Undo", "A held gesture is one entry, and Esc takes it
    /// back whole".
    ///
    /// Runs pre-record, so the move lands in `Document` before the pass that draws the moved items,
    /// which paint at the cursor with no relayout retry.
    pub(crate) fn input(&mut self, ui: &Ui, stage: &mut Stage<'_, UnsettledCtx<'_>>) {
        let ctx = stage.ctx;
        let graph_ctx = ctx.graph_ctx();
        // An item deleted mid-drag (breaker swipe, undo) takes its drag with it.
        if self
            .anchor
            .as_ref()
            .is_some_and(|anchor| !graph_ctx.view().holds(anchor.grab.item))
        {
            self.anchor = None;
        }
        let Some(anchor) = &self.anchor else {
            return;
        };
        let resp = ui.response_for(anchor.grab.handle);
        // `drag_started` on a still-active anchor means a new gesture latched on the same widget;
        // emitting with the stale start positions would snap the group back, so the caller's latch
        // scan picks the new one up instead.
        if resp.left.drag.started() {
            self.anchor = None;
            return;
        }
        if ctx.cancelled() {
            // The gesture's open entry goes back, a joined spawn too; where an edit in between
            // sealed the frames before it, the members go back to where the drag latched them.
            stage
                .out
                .push_cancel(anchor.gesture, graph_ctx.graph(), anchor.frame(Vec2::ZERO));
            self.anchor = None;
            return;
        }
        // No delta is the release alone: a pointer off the surface keeps its travel.
        if resp.left.drag.delta().is_none() {
            self.anchor = None;
            return;
        }
        if let Some(offset) = anchor.offset(ui, graph_ctx) {
            stage
                .out
                .extend_graph_in(anchor.gesture, graph_ctx.graph(), [anchor.frame(offset)]);
        }
    }
}

impl Anchor {
    /// How far the pointer is from the pressed place, in world units; `None` off the surface.
    fn offset(&self, ui: &Ui, graph_ctx: GraphCtx<'_>) -> Option<Vec2> {
        let pointer = canvas::world_pointer(ui, graph_ctx.graph(), graph_ctx.camera())?;
        Some(pointer - self.pressed_at)
    }

    /// The frame of this drag that puts every member at its start plus `offset`.
    fn frame(&self, offset: Vec2) -> GraphIntent {
        GraphIntent::MoveSelection {
            members: Rc::clone(&self.grab.members),
            offset,
        }
    }
}

/// The group drag of `node`, pressed on its `handle`: with the selection when the node is in it,
/// else alone, selected, with the ties inside it.
pub(crate) fn node_grab(node: NodeCtx<'_>, handle: WidgetId) -> GrabStart {
    let graph_ctx = node.graph_ctx;
    let item = ItemId::Node(node.node_id);
    let (members, joined) = if graph_ctx.is_selected(item) {
        (selected_group(graph_ctx), Vec::new())
    } else {
        let alone = vec![DragStart {
            item,
            pos: node.pos,
        }];
        let selects = GraphIntent::click(ClickMode::Replace, graph_ctx.selected(), item);
        (with_inner_ties(graph_ctx.view(), alone), selects.collect())
    };
    GrabStart {
        grab: Grab {
            item,
            held_by: item,
            members,
            handle,
        },
        joined,
    }
}

/// The selection's members at their current positions, with the ties inside its nodes:
/// [`GroupDrag::latch`]'s `members` for a drag that grabbed an already-selected member.
pub(crate) fn selected_group(graph_ctx: GraphCtx<'_>) -> Rc<[DragStart]> {
    let view = graph_ctx.view();
    let nodes = graph_ctx
        .nodes()
        .filter(|n| graph_ctx.is_selected(ItemId::Node(n.node_id)))
        .map(|n| DragStart {
            item: ItemId::Node(n.node_id),
            pos: n.pos,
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
