//! [`Gestures`]: the canvas's controllers, and what the frame's input means among them.

use std::mem;

use palantir::{EditableLabel, Key, Modifiers, PointerAction, PointerButton, PointerEdge};
use scenarium::{Node, NodeId};

use crate::core::document::item_id::ItemId;
use crate::core::document::tie::TieId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::core::edit::graph_intent::drag_start::DragStart;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas::Aim;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::{
    CanvasGesture, CanvasInput, Escape, EscapeScope, PointerClaim,
};
use crate::gui::pane::graph_ui::gesture::breaker_ui::BreakerUi;
use crate::gui::pane::graph_ui::gesture::group_drag::{self, GroupDrag};
use crate::gui::pane::graph_ui::gesture::new_node_ui::{NewNodeUi, Purpose};
use crate::gui::pane::graph_ui::gesture::node_menu_ui::NodeMenuUi;
use crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::CameraGesture;
use crate::gui::pane::graph_ui::gesture::preview_drag;
use crate::gui::pane::graph_ui::gesture::selection_ui::SelectionUi;
use crate::gui::pane::graph_ui::gesture::subscription_ui::SubscriptionUi;
use crate::gui::pane::graph_ui::gesture::tie_ui::TieUi;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_menu_ui::TieMenuUi;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_widget::{self, TieWidgets};
use crate::gui::pane::graph_ui::gesture::wire_ui::WireUi;
use crate::gui::pane::graph_ui::scene::tie_layout::TieLayout;
use crate::gui::pane::graph_ui::unsettled_ctx::UnsettledCtx;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::Ui;

/// The controllers of the gestures in flight, which the canvas drives once a frame on the input
/// stage and whose popups and previews it records. Apart from the geometry, so one borrows mutably
/// beside a shared borrow of the other.
///
/// Refused: a `Controller` trait, as the set is closed and the order of calls is the design;
/// replacing the group on a reset, which throws away the buffers each grows.
#[derive(Debug, Default)]
pub(crate) struct Gestures {
    /// The one group drag a pointer holds, latched off a node's, a tie's or a preview spawn's
    /// press.
    pub(crate) group_drag: GroupDrag,
    pub(crate) breaker_ui: BreakerUi,
    pub(crate) wire_ui: WireUi,
    pub(crate) subscription_ui: SubscriptionUi,
    pub(crate) new_node_ui: NewNodeUi,
    pub(crate) node_menu: NodeMenuUi,
    pub(crate) selection_ui: SelectionUi,
    pub(crate) tie_ui: TieUi,
    pub(crate) tie_widgets: TieWidgets,
    pub(crate) tie_menu: TieMenuUi,
    pub(crate) camera: CameraGesture,
    /// The frame's edges, kept so each frame reuses the capacity: at most three a button.
    actions: Vec<PointerAction>,
}

impl Gestures {
    /// Drops every in-flight gesture, keeping the buffers the controllers grow. Destructured so a
    /// field added here does not compile until it is dropped or named as surviving.
    pub(crate) fn reset(&mut self) {
        let Self {
            group_drag,
            breaker_ui,
            wire_ui,
            subscription_ui,
            new_node_ui,
            node_menu,
            selection_ui,
            tie_ui,
            tie_widgets,
            tie_menu,
            camera,
            actions: _,
        } = self;
        breaker_ui.reset();
        wire_ui.reset();
        group_drag.reset();
        subscription_ui.reset();
        new_node_ui.reset();
        node_menu.reset();
        selection_ui.reset();
        tie_ui.reset();
        tie_widgets.reset();
        tie_menu.reset();
        camera.reset();
    }

    /// Whether a gesture, a menu or the palette is in flight, which Esc cancels before it would
    /// deselect. Destructured like [`Self::reset`].
    pub(crate) const fn in_flight(&self) -> bool {
        let Self {
            group_drag,
            breaker_ui,
            wire_ui,
            subscription_ui,
            new_node_ui,
            node_menu,
            selection_ui,
            tie_ui,
            tie_widgets,
            tie_menu,
            camera,
            actions: _,
        } = self;
        group_drag.in_flight()
            || breaker_ui.in_flight()
            || wire_ui.in_flight()
            || subscription_ui.in_flight()
            || new_node_ui.in_flight()
            || node_menu.in_flight()
            || selection_ui.in_flight()
            || tie_ui.in_flight()
            || tie_widgets.in_flight()
            || tie_menu.in_flight()
            || camera.in_flight()
    }

    /// Whether a gesture holds a pressed button. A second one latches none beside it, but for the
    /// camera's, which moves the canvas under any. Destructured like [`Self::reset`].
    const fn pointer_held(&self) -> bool {
        let Self {
            group_drag,
            breaker_ui,
            wire_ui,
            subscription_ui,
            new_node_ui: _,
            node_menu: _,
            selection_ui,
            tie_ui,
            tie_widgets,
            tie_menu: _,
            camera: _,
            actions: _,
        } = self;
        group_drag.in_flight()
            || breaker_ui.in_flight()
            || wire_ui.in_flight()
            || subscription_ui.in_flight()
            || selection_ui.in_flight()
            || tie_ui.in_flight()
            || tie_widgets.in_flight()
    }

    /// What an Esc acts on over `panes`, every pane in view.
    pub(crate) fn escape_scope<'a>(panes: impl IntoIterator<Item = &'a Self>) -> EscapeScope {
        if panes.into_iter().any(Self::in_flight) {
            EscapeScope::Gestures
        } else {
            EscapeScope::Selection
        }
    }

    /// Whether a gesture of one of `panes` holds the pointer.
    pub(crate) fn pointer_claim<'a>(panes: impl IntoIterator<Item = &'a Self>) -> PointerClaim {
        if panes.into_iter().any(Self::pointer_held) {
            PointerClaim::Held
        } else {
            PointerClaim::Free
        }
    }

    /// Whether a press or a click may act: a second button starts nothing beside a gesture that
    /// holds the pointer, in this pane or another, as Pointer Events fire no second `pointerdown`
    /// for a chorded button ([Pointer Events 3](https://www.w3.org/TR/pointerevents3/)).
    const fn may_act(&self, input: CanvasInput) -> bool {
        matches!(input.others, PointerClaim::Free) && !self.pointer_held()
    }

    /// The item whose widget holds the pointer for the gesture in flight, of which there is at most
    /// one. The canvas records it wherever the camera goes: palantir ends the press of a widget
    /// that left the cascade, which every gesture reads as its release.
    pub(crate) fn held_item(&self) -> Option<ItemId> {
        self.wire_ui
            .held_node()
            .or_else(|| self.subscription_ui.held_node())
            .map(ItemId::Node)
            .or_else(|| self.group_drag.held_by())
            .or_else(|| self.tie_widgets.held_tie().map(ItemId::Tie))
    }

    /// What this frame's input means on the canvas, read once ahead of every controller. Esc
    /// cancels what is in flight whatever the modifiers: Ctrl still held from a spawn drag's chord
    /// must not swallow the cancel. Deselect is plain Esc alone, with nothing in flight in any
    /// pane, and in the active graph alone. Both read every frame, so each stays watched.
    pub(crate) fn read_input(
        &self,
        ui: &mut Ui,
        graph_ctx: GraphCtx<'_>,
        scope: EscapeScope,
        others: PointerClaim,
    ) -> CanvasInput {
        let cancel = ui.key_pressed(Key::Escape);
        let plain = ui.shortcut_pressed(Key::Escape);
        let active = graph_ctx.graph() == graph_ctx.document().active();
        let escape = match scope {
            EscapeScope::Gestures if cancel && self.in_flight() => Escape::Cancels,
            EscapeScope::Selection if plain && active => Escape::Deselects,
            EscapeScope::Gestures | EscapeScope::Selection => Escape::Unpressed,
        };
        let canvas = ui.response_for(canvas::outer_wid(graph_ctx.graph()));
        CanvasInput {
            gesture: CanvasGesture::classify(&canvas, ui.modifiers()),
            escape,
            others,
        }
    }

    /// Drops what an edit since the input stage took the start of.
    pub(crate) fn settle(&mut self, graph_ctx: GraphCtx<'_>) {
        self.wire_ui.settle(graph_ctx);
        self.subscription_ui.settle(graph_ctx);
    }

    pub(crate) fn before_geometry(&mut self, ui: &mut Ui, stage: &mut Stage<'_, UnsettledCtx<'_>>) {
        self.group_drag.input(ui, stage);
        self.tie_widgets.input(ui, stage);
    }

    /// `ties` is the layout the last record drew, whose targets this frame's presses landed on.
    pub(crate) fn input(
        &mut self,
        ui: &mut Ui,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
        ties: &TieLayout,
    ) {
        let input = stage.ctx.input();
        // Both port-drag claimants sit after the rebuild so they read this frame's drag edges and
        // centers; `preview_drag::modifier_held` keeps them disjoint.
        if self.may_act(input)
            && let Some(start) = preview_drag::start(ui, stage.ctx)
        {
            self.group_drag
                .latch(start, stage.ctx.graph_ctx(), ui, stage.out);
        }
        if self.may_act(input) {
            self.wire_ui.latch(ui, stage.ctx.geometry());
        }
        let dropped = self.wire_ui.input(ui, stage);
        if self.may_act(input) {
            self.subscription_ui.latch(stage.ctx.geometry());
        }
        self.subscription_ui.input(stage);
        let latching = input.gesture.filter(|_| self.may_act(input));
        self.selection_ui.input(ui, stage, latching);
        self.breaker_ui.input(ui, stage, latching);
        self.tie_ui.input(ui, stage, latching);
        let added = latching == Some(CanvasGesture::NewNode);
        if let Some(purpose) = dropped
            .map(Purpose::Wire)
            .or_else(|| added.then_some(Purpose::Add))
        {
            let graph_ctx = stage.ctx.graph_ctx();
            if let Some(aim) = Aim::of(ui, graph_ctx, ui.peek_pointer_pos()) {
                self.new_node_ui.open(graph_ctx, purpose, aim);
            }
        }

        let mut actions = mem::take(&mut self.actions);
        actions.clear();
        actions.extend(ui.pointer_actions());
        for &action in &actions {
            self.act_on(ui, action, stage, ties);
        }
        self.actions = actions;
    }

    /// Acts on `action` when it is the canvas's and no gesture holds the pointer: a click on the
    /// bare canvas, and a click or a drag's latch on a node's handle, a tie or its knob.
    fn act_on(
        &mut self,
        ui: &mut Ui,
        action: PointerAction,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
        ties: &TieLayout,
    ) {
        if !self.may_act(stage.ctx.input()) {
            return;
        }
        let (graph, view) = (stage.ctx.graph_ctx().graph(), stage.ctx.graph_ctx().view());
        if action.id == canvas::outer_wid(graph) {
            deselect_on_click(action, stage);
            return;
        }
        if let Some(tie) = tie_widget::pressed_tie(ties, graph, action.id)
            && view.ties.contains_key(&tie)
        {
            self.act_on_tie(ui, tie, action, stage);
            return;
        }
        if let Some(&tie) = view
            .ties
            .keys()
            .find(|&&tie| wid::tie_knob(graph, tie) == action.id)
        {
            self.tie_widgets.act_on_knob(ui, tie, action, stage, ties);
            return;
        }
        let handles =
            |node: NodeId| wid::drag_handles(graph, node).any(|handle| handle == action.id);
        if let Some(node) = view
            .node_placements
            .keys()
            .copied()
            .find(|&node| handles(node))
        {
            self.act_on_node(ui, node, action, stage);
        }
    }

    /// On a body, a left click selects, Shift toggles, and a right click opens its menu; a left
    /// drag on either handle grabs the node, unless the handle is a title whose field is open.
    fn act_on_node(
        &mut self,
        ui: &mut Ui,
        node: NodeId,
        action: PointerAction,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
    ) {
        let graph_ctx = stage.ctx.graph_ctx();
        let on_body = action.id == wid::body(graph_ctx.graph(), node);
        match (action.edge, action.button) {
            // A double click on an instance enters its compound; its first click selected it.
            (PointerEdge::Clicked { count: 2 }, PointerButton::Left)
                if let Some(compound) = on_body
                    .then(|| graph_ctx.body().find(node).and_then(Node::compound))
                    .flatten() =>
            {
                let through = graph_ctx.through().map(|path| path.child(node));
                stage.out.push_enter(compound, through);
            }
            (PointerEdge::Clicked { .. }, PointerButton::Left) if on_body => {
                let mode = ClickMode::with_shift(ui.modifiers().contains(Modifiers::SHIFT));
                stage.out.extend_graph(
                    stage.ctx.graph_ctx().graph(),
                    GraphIntent::click(mode, graph_ctx.selected(), ItemId::Node(node)),
                );
            }
            (PointerEdge::Clicked { .. }, PointerButton::Right) if on_body => {
                let opened = self.node_menu.open_on(ui, graph_ctx, node);
                stage
                    .out
                    .extend_graph(stage.ctx.graph_ctx().graph(), opened);
            }
            (PointerEdge::DragStarted, PointerButton::Left)
                if !EditableLabel::is_editing(ui, action.id) =>
            {
                let start = DragStart {
                    item: ItemId::Node(node),
                    pos: graph_ctx.view().node_placements[&node].pos,
                };
                let start = group_drag::grab(graph_ctx, start, action.id);
                self.group_drag.latch(start, graph_ctx, ui, stage.out);
            }
            _ => {}
        }
    }

    fn act_on_tie(
        &mut self,
        ui: &mut Ui,
        tie: TieId,
        action: PointerAction,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
    ) {
        let graph_ctx = stage.ctx.graph_ctx();
        match (action.edge, action.button) {
            (PointerEdge::Clicked { .. }, PointerButton::Left) => {
                let mode = ClickMode::with_shift(ui.modifiers().contains(Modifiers::SHIFT));
                stage.out.extend_graph(
                    stage.ctx.graph_ctx().graph(),
                    GraphIntent::click(mode, graph_ctx.selected(), ItemId::Tie(tie)),
                );
            }
            (PointerEdge::Clicked { .. }, PointerButton::Right) => {
                let opened = self.tie_menu.open_on(ui, graph_ctx, tie);
                stage
                    .out
                    .extend_graph(stage.ctx.graph_ctx().graph(), opened);
            }
            (PointerEdge::DragStarted, PointerButton::Left) => {
                let start = DragStart {
                    item: ItemId::Tie(tie),
                    pos: graph_ctx.view().ties[&tie].pos,
                };
                let start = group_drag::grab(graph_ctx, start, action.id);
                self.group_drag.latch(start, graph_ctx, ui, stage.out);
            }
            _ => {}
        }
    }
}

/// A left click clears the selection, unless it is the one a double click opens the palette on.
fn deselect_on_click(action: PointerAction, stage: &mut Stage<'_, CanvasCtx<'_>>) {
    if matches!(action.edge, PointerEdge::Clicked { .. })
        && action.button == PointerButton::Left
        && stage.ctx.gesture() == Some(CanvasGesture::Deselect)
        && !stage.ctx.graph_ctx().selected().is_empty()
    {
        stage.out.push_graph(
            stage.ctx.graph_ctx().graph(),
            GraphIntent::clear_selection(),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Vec2;
    use palantir::{Modifiers, PointerButton, WidgetId};
    use scenarium::{EventPort, GraphId, InputPort, NodeId, OutputPort, PortId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tie::TieId;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::preview_func;
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;
    use crate::gui::port_ref::PortRef;

    /// A wire from `node` through a selected `tie`, and a preview func to spawn.
    struct Held {
        h: CanvasHarness,
        node: NodeId,
        tie: TieId,
    }

    struct Case {
        what: &'static str,
        modifiers: Modifiers,
        handle: fn(&Held) -> WidgetId,
        in_flight: fn(&CanvasHarness) -> bool,
    }

    fn fixture() -> Held {
        let mut fixture = DocumentFixture::default();
        fixture.library.add(preview_func::func(Arc::default()));
        let node = fixture.node_at(Vec2::new(40.0, 200.0));
        let to = fixture.node_at(Vec2::new(700.0, 200.0));
        let wire = fixture.wire(
            OutputPort::new(node, PortId::new(1)),
            InputPort::new(to, PortId::new(1)),
        );
        let tie = fixture.tie(Vec2::new(470.0, 450.0), [wire]);
        fixture.document.main_view.selected.insert(ItemId::Tie(tie));
        let mut h = CanvasHarness::new(fixture);
        h.prime(3);
        Held { h, node, tie }
    }

    /// A second button starts nothing beside the gesture held: the right button's cut across a
    /// wire, its click on bare canvas, on another node, on a tie and on a port do nothing while the
    /// left holds a node. The cut starts once the node is let go, and so does the port's menu.
    #[test]
    fn one_gesture_holds_the_pointer_at_a_time() {
        let Held { mut h, node, tie } = fixture();
        let menu = |h: &CanvasHarness| h.ui.widgets(Some("Clear binding")).len();
        let from = h.node_center(node);
        let other = *h
            .document()
            .main_view
            .node_placements
            .keys()
            .find(|&&other| other != node)
            .unwrap();
        let port = h.port_center(PortRef::input(other, PortId::new(1)));
        let clicked = [
            h.screen(Vec2::new(300.0, 700.0)),
            h.node_center(other),
            h.ui.rect(wid::tie_tile(GraphId::Main, tie, 0))
                .unwrap()
                .center(),
            port,
        ];
        h.ui.press(from, PointerButton::Left);
        h.frame();
        h.ui.drag_to(from + Vec2::new(0.0, 300.0));
        h.frame();
        assert!(h.graph_ui.gestures.group_drag.in_flight());
        for at in clicked {
            h.advance_past_double_click();
            h.ui.press(at, PointerButton::Right);
            h.frame();
            h.ui.release(PointerButton::Right);
            let raised = h.frame();
            assert!(
                raised
                    .iter()
                    .all(|intent| matches!(intent, GraphIntent::MoveSelection { .. })),
                "{at:?}: {raised:?}"
            );
            h.frame();
            let gestures = &h.graph_ui.gestures;
            assert!(!gestures.new_node_ui.in_flight(), "{at:?}");
            assert!(!gestures.node_menu.in_flight(), "{at:?}");
            assert!(!gestures.tie_menu.in_flight(), "{at:?}");
            assert_eq!(menu(&h), 0, "{at:?}");
            assert!(gestures.group_drag.in_flight(), "{at:?}");
        }
        let stroke = |h: &mut CanvasHarness| {
            let at = h.screen(Vec2::new(300.0, 700.0));
            h.ui.press(at, PointerButton::Right);
            h.frame();
            h.ui.drag_to(at + Vec2::new(40.0, 0.0));
            h.frame();
            h.graph_ui.gestures.breaker_ui.in_flight()
        };
        assert!(!stroke(&mut h));
        assert!(h.graph_ui.gestures.group_drag.in_flight(), "it goes on");
        h.ui.release(PointerButton::Right);
        h.ui.release(PointerButton::Left);
        h.prime(3);
        assert!(!h.graph_ui.gestures.group_drag.in_flight());
        assert!(stroke(&mut h));
        h.ui.release(PointerButton::Right);
        h.prime(3);
        h.advance_past_double_click();
        h.ui.right_click(port);
        h.prime(2);
        assert_eq!(menu(&h), 1, "the port's menu opens again");
    }

    /// A gesture goes on while the camera carries the item that holds it out of view: the item
    /// stays recorded, so its press is not ended under the pointer.
    #[test]
    fn a_gesture_outlives_the_cull_of_the_item_that_holds_it() {
        let cases = [
            Case {
                what: "wire",
                modifiers: Modifiers::NONE,
                handle: |held| {
                    wid::port_circle(GraphId::Main, PortRef::output(held.node, PortId::new(1)))
                },
                in_flight: |h| h.graph_ui.gestures.wire_ui.in_flight(),
            },
            Case {
                what: "event wire",
                modifiers: Modifiers::NONE,
                handle: |held| {
                    wid::event_glyph(GraphId::Main, EventPort::new(held.node, PortId::new(1)))
                },
                in_flight: |h| h.graph_ui.gestures.subscription_ui.in_flight(),
            },
            Case {
                what: "node",
                modifiers: Modifiers::NONE,
                handle: |held| wid::footer(GraphId::Main, held.node),
                in_flight: |h| h.graph_ui.gestures.group_drag.in_flight(),
            },
            Case {
                what: "preview",
                modifiers: Modifiers::CTRL,
                handle: |held| {
                    wid::port_circle(GraphId::Main, PortRef::output(held.node, PortId::new(1)))
                },
                in_flight: |h| h.graph_ui.gestures.group_drag.in_flight(),
            },
            Case {
                what: "tie",
                modifiers: Modifiers::NONE,
                handle: |held| wid::tie_tile(GraphId::Main, held.tie, 0),
                in_flight: |h| h.graph_ui.gestures.group_drag.in_flight(),
            },
            Case {
                what: "knob",
                modifiers: Modifiers::NONE,
                handle: |held| wid::tie_knob(GraphId::Main, held.tie),
                in_flight: |h| h.graph_ui.gestures.tie_widgets.in_flight(),
            },
        ];
        for Case {
            what,
            modifiers,
            handle,
            in_flight,
        } in cases
        {
            let mut held = fixture();
            let handle = handle(&held);
            let h = &mut held.h;
            let from = h.ui.rect(handle).expect("the handle shows").center();
            h.ui.hold_modifiers(modifiers);
            h.ui.press(from, PointerButton::Left);
            h.frame_applied();
            h.ui.drag_to(from + Vec2::new(40.0, 0.0));
            h.frame_applied();
            assert!(in_flight(h), "{what} latches");
            h.document_mut().main_view.viewport.pan = Vec2::new(-5000.0, -5000.0);
            for _ in 0..3 {
                h.frame_applied();
                assert!(in_flight(h), "{what} goes on");
                assert!(!h.graph_ui.gestures.new_node_ui.in_flight(), "{what}");
            }
            h.ui.release(PointerButton::Left);
            h.frame_applied();
            assert!(!in_flight(h), "{what} ends on the release");
            assert_eq!(
                h.graph_ui.gestures.new_node_ui.in_flight(),
                what == "wire",
                "a wire let go over bare canvas opens the palette: {what}"
            );
        }
    }
}
