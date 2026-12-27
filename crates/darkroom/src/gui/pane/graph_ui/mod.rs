//! The graph pane: the band over it, the pan/zoom canvas, and everything recorded on it.
//!
//! [`scene`] is what a pass reads, [`gesture`] turns input into intents, [`draw`] draws between the
//! node bodies and [`node_ui`] is the body itself. [`canvas`] holds the two nested canvases' ids
//! and the coordinate space between them.
//!
//! This file is [`GraphUi`]: its cross-frame state, the two phases that drive it
//! ([`GraphUi::input`] and [`GraphUi::record`]) and the cache sweep ([`GraphUi::retain_nodes`]).

pub(crate) mod canvas;
pub(crate) mod canvas_bg;
pub(crate) mod canvas_ctx;
pub(crate) mod canvas_input;
pub(crate) mod draw;
pub(crate) mod draw_ctx;
pub(crate) mod empty_hint;
pub(crate) mod gesture;
pub(crate) mod node_ui;
pub(crate) mod pane_header;
pub(crate) mod probe;
pub(crate) mod scene;
pub(crate) mod selection;
pub(crate) mod unsettled_ctx;
pub(crate) mod wid;

use crate::gui::frame::library_action::LibraryAction;
use crate::gui::ui_action::Ui;
use glam::Vec2;
use palantir::{Chrome, Configure, EditableLabel, Panel, Sense, SizeSpec, TranslateScale};
use scenarium::{CompoundId, Graph};

use crate::core::document::graph_revision::GraphRevision;
use crate::core::document::viewport::Viewport;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::command::clip_commands;
use crate::gui::frame::canvas_action::{CanvasAction, CanvasMenu};
use crate::gui::frame::pane_ask::PaneAsk;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::canvas::Aim;
use crate::gui::pane::graph_ui::canvas_bg::CanvasBg;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::{Escape, EscapeScope, PointerClaim};
use crate::gui::pane::graph_ui::draw::wire::{WireEmphasis, WirePass, WireSet};
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::gestures::Gestures;
use crate::gui::pane::graph_ui::gesture::new_node_ui::Purpose;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_widget::TiePass;
use crate::gui::pane::graph_ui::node_ui::{NodePass, NodeUi};
use crate::gui::pane::graph_ui::pane_header::PaneHeader;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::scene::cull_region::CullRegion;
use crate::gui::pane::graph_ui::scene::detail_level::DetailLevel;
use crate::gui::pane::graph_ui::scene::tie_layout::{TieLayout, WireSpan};
use crate::gui::pane::graph_ui::scene::wire::WireForm;
use crate::gui::pane::graph_ui::selection::Selection;
use crate::gui::pane::graph_ui::unsettled_ctx::UnsettledCtx;

/// The graph pane's UI state: cross-frame geometry, the `NodeUi`, the inspection panels and the
/// in-flight gesture controllers.
///
/// One per graph a tab shows; two can be on screen, so what one key or pointer does across panes is
/// `MainWindow`'s.
///
/// **Bare-canvas gesture arbitration.**
/// [`CanvasGesture::classify`](canvas_input::CanvasGesture::classify) resolves once per frame, in
/// `input`, which gesture latches; each controller consumes only its own variant. Scroll and pinch
/// coexist with the latch gestures, so they stay in `CameraGesture::input`. Node panels and port
/// circles hit-test first in the inner canvas, so a gesture reaches the bare canvas only when it
/// missed them.
#[derive(Default, Debug)]
pub(crate) struct GraphUi {
    /// The record frame [`Self::input`] last ran on, or `None` before its first.
    ///
    /// Input runs only while a pane shows the graph, so a gap means the canvas was away. Counted by
    /// [`Window::record_frame_idx`](palantir::Window::record_frame_idx), not [`Window::render_frame_idx`](palantir::Window::render_frame_idx), which also counts paint-only frames
    /// (an idle caret blink) and would open a false gap that drops in-flight gestures.
    last_input_frame: Option<u64>,
    bg: CanvasBg,
    /// Port centers, node sizes and world rects, rebuilt in [`Self::input`]. Outlives the scene (a
    /// culled node's ports still resolve off it), so [`Self::retain_nodes`] sweeps it. Tests read
    /// it through `internals`' `GraphUi::geometry`.
    geometry: CanvasGeometry,
    ties: TieLayout,
    /// The body of each node; keeps focus hysteresis and scratch, no gesture.
    node_ui: NodeUi,
    /// The controllers in flight, each dropped by [`Self::open_pass`] on a tab switch.
    pub(crate) gestures: Gestures,
    /// What a command outside the canvas (status bar link, menu, chord) asked of this pane,
    /// answered in the next input stage, which has the settled geometry. One slot: the last ask of
    /// a frame wins.
    ask: Option<PaneAsk>,
    /// The graph revision the node caches were last swept at; a node leaves only with a step that
    /// moves it.
    swept_at: Option<GraphRevision>,
    /// The definition revision the last record drew, which the rects of the next input stage are
    /// laid out from.
    recorded_at: Option<u64>,
    /// Whether another pane held the pointer when this one last read its input.
    others: PointerClaim,
    header: PaneHeader,
}

impl GraphUi {
    pub(crate) const fn ask(&mut self, ask: PaneAsk) {
        self.ask = Some(ask);
    }

    /// Do what a chip of the band over the canvas asked of the library.
    pub(crate) fn answer_library(
        &mut self,
        compound: CompoundId,
        action: LibraryAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        self.header.library.answer(compound, action, stage);
    }

    /// Do what a row over the canvas asked.
    pub(crate) fn answer(&mut self, action: CanvasAction, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let gestures = &mut self.gestures;
        match action {
            CanvasAction::CloseMenu(CanvasMenu::Palette) => gestures.new_node_ui.close(),
            CanvasAction::CloseMenu(CanvasMenu::Node) => gestures.node_menu.reset(),
            CanvasAction::CloseMenu(CanvasMenu::Tie) => gestures.tie_menu.reset(),
            CanvasAction::PickNode(idx) => {
                gestures.new_node_ui.pick(idx, stage);
            }
        }
    }

    pub(crate) fn sweep(&mut self, graph: &Graph, revision: GraphRevision) {
        if self.swept_at != Some(revision) {
            self.retain_nodes(graph);
            self.swept_at = Some(revision);
        }
    }

    /// See [`CanvasGeometry::retain_nodes`].
    pub(crate) fn retain_nodes(&mut self, graph: &Graph) {
        self.geometry.retain_nodes(|node_id| graph.holds(node_id));
    }

    /// Whether this input stage is the canvas's first after being away, or its first ever. That
    /// edge owes a relayout: a canvas that never recorded has no cached geometry, and a dock op
    /// raises no edit fact.
    ///
    /// The previous frame and *this* frame (the input stage and a settle read the same
    /// [`Window::record_frame_idx`](palantir::Window::record_frame_idx)) both mean *still here*; only a wider gap is an absence.
    fn appearing(&mut self, frame: u64) -> bool {
        let appearing = self
            .last_input_frame
            .is_none_or(|last| last.saturating_add(1) < frame);
        self.last_input_frame = Some(frame);
        appearing
    }

    pub(crate) fn input(
        &mut self,
        ui: &mut Ui,
        escape: EscapeScope,
        others: PointerClaim,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        let graph_ctx = stage.ctx;
        self.open_pass(ui.record_frame_idx(), stage.out);
        // One classification for the whole frame; each controller applies it to its own state, and
        // one with nothing in flight does nothing.
        let input = self.gestures.read_input(ui, graph_ctx, escape, others);
        self.others = others;
        let camera = self
            .gestures
            .camera
            .input(ui, &mut stage.with(UnsettledCtx::new(graph_ctx, input)));
        // The record draws through the camera this frame leaves, so every later controller reads
        // the pointer through it.
        let graph_ctx = graph_ctx.with_camera(camera.landed(ui.display()));
        let unsettled = UnsettledCtx::new(graph_ctx, input);
        self.gestures
            .before_geometry(ui, &mut stage.with(unsettled));
        self.geometry.rebuild(ui, graph_ctx, self.recorded_at);
        self.gestures.input(
            ui,
            &mut stage.with(CanvasCtx::new(unsettled, &self.geometry)),
            &self.ties,
        );
        if input.escape == Escape::Deselects && !graph_ctx.selected().is_empty() {
            stage
                .out
                .push_graph(graph_ctx.graph(), GraphIntent::clear_selection());
        }
        // Taking the table back `&mut` is what ends the stage above: nothing below may read it.
        self.finish_geometry(ui, stage);
        self.answer_ask(ui, &mut stage.with(graph_ctx));
    }

    /// Answers a palette, a rename or a paste a command asked for; a framing is
    /// [`Self::finish_geometry`]'s.
    fn answer_ask(&mut self, ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let graph_ctx = stage.ctx;
        match self.ask {
            Some(PaneAsk::AddNode) => {
                self.gestures.new_node_ui.open(ui, graph_ctx, Purpose::Add);
            }
            Some(PaneAsk::Paste) => {
                if let Some(aim) = Aim::of(ui, graph_ctx) {
                    clip_commands::paste(
                        ui,
                        graph_ctx.document(),
                        graph_ctx.graph(),
                        graph_ctx.library(),
                        aim.world,
                        stage.out,
                    );
                }
            }
            Some(PaneAsk::Replace(node_id)) => {
                if graph_ctx.contains(node_id) {
                    let purpose = Purpose::Replace(node_id);
                    self.gestures.new_node_ui.open(ui, graph_ctx, purpose);
                }
            }
            Some(PaneAsk::Rename(node_id)) => {
                if let Some(node) = graph_ctx.node(node_id) {
                    if let Some(to) = self.camera_showing(ui, node) {
                        stage
                            .out
                            .push_graph(graph_ctx.graph(), GraphIntent::SetViewport { to });
                    }
                    EditableLabel::start_editing(ui, wid::rename(graph_ctx.graph(), node_id));
                }
            }
            Some(PaneAsk::Frame(_)) | None => return,
        }
        self.ask = None;
    }

    /// The camera with the title of `node` at the pane's center, at the zoom it has; `None` for one
    /// in view. A field opens only on a node that records, and a command its node is out of view of
    /// moves the camera to it, as focusing an element of a page scrolls it into view
    /// ([`focus()`](https://developer.mozilla.org/en-US/docs/Web/API/HTMLElement/focus)).
    fn camera_showing(&self, ui: &Ui, node: NodeCtx<'_>) -> Option<Viewport> {
        let camera = node.graph_ctx.camera();
        let pane = canvas::size(ui, node.graph_ctx.graph())?;
        let title = self
            .geometry
            .node_world_rect(node.node_id, node.pos)
            .map_or(node.pos, |rect| {
                rect.min + Vec2::new(rect.size.w * 0.5, 0.0)
            });
        let shown = title * camera.zoom + camera.pan;
        let inside = shown.cmpge(Vec2::ZERO).all() && shown.cmplt(pane).all();
        (!inside).then(|| Viewport {
            pan: pane * 0.5 - title * camera.zoom,
            zoom: camera.zoom,
        })
    }

    /// Readies the canvas for a record pass no input stage ran just before (the one past the first
    /// frame's warmup, and a second pass): rebuilds the geometry and lands a framing the last
    /// record raised. Refused: replaying the input stage, which ran each gesture again on a level
    /// read.
    pub(crate) fn settle(&mut self, ui: &Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        self.open_pass(ui.record_frame_idx(), stage.out);
        self.geometry.rebuild(ui, stage.ctx, self.recorded_at);
        self.gestures.settle(stage.ctx);
        self.finish_geometry(ui, stage);
    }

    /// What opens every pass: a canvas back from being away drops the gesture state it left latched
    /// (a held drag would resume under a pointer that moved on), forgets any ask but a framing, and
    /// owes a relayout.
    fn open_pass(&mut self, frame: u64, out: &mut Requests) {
        if self.appearing(frame) {
            self.gestures.reset();
            self.node_ui.reset();
            out.owe_relayout();
            // A palette, a rename or a paste asked of a pane that went away is not owed on its
            // return; a framing is.
            if !matches!(self.ask, Some(PaneAsk::Frame(_))) {
                self.ask = None;
            }
        }
    }

    /// What follows a rebuilt geometry on any path: snapped ports read as hovered, a pending
    /// framing lands, and a node with no measured size owes a relayout. Such a node records hidden
    /// until its rects let its wires draw, so this ends with the next record.
    fn finish_geometry(&mut self, ui: &Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        if self.geometry.has_unmeasured() {
            stage.out.owe_relayout();
        }
        // Both wire gestures have settled their snap targets, and the flags this writes are
        // document-unique, so the draw reads finished geometry.
        self.gestures.wire_ui.bake_snap_hover(&mut self.geometry);
        self.gestures
            .subscription_ui
            .bake_snap_hover(&mut self.geometry);
        // A pane just opened has no size yet, nor its nodes: the ask stays until it has both.
        if let Some(PaneAsk::Frame(framing)) = self.ask
            && !self.geometry.has_unmeasured()
            && let Some(pane) = canvas::size(ui, stage.ctx.graph())
        {
            self.ask = None;
            let moved = framing.intent(pane, stage.ctx, &self.geometry);
            stage.out.extend_graph(stage.ctx.graph(), moved);
        }
    }

    /// Records one graph pane: its popups, the canvas and the band over it, scoped to `graph_ctx`.
    /// Requests land on the stage in the order raised.
    ///
    /// The first record of a definition owes a pass, as the wires it draws end where the last one
    /// put their ports: this debt gets an edit measured, where the drain's
    /// ([`Requests::owe_after`]) gets it recorded. So a wire is off its port for one frame at most,
    /// after an edit a widget raised. Refused: finer facts of an edit, a list each step has to keep
    /// right.
    pub(crate) fn record(&mut self, ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let drawn = stage.ctx.open().definition_revision();
        if self.recorded_at.replace(drawn) != Some(drawn) {
            stage.out.owe_relayout();
        }
        self.record_popups(ui, stage);
        // The band records after the canvas, so its pills hit-test above it.
        Panel::zstack()
            .id_salt("graph_pane")
            .size(SizeSpec::FILL)
            .show(ui, |ui| {
                self.record_canvas(ui, stage);
                self.header.show(ui, stage.ctx);
            });
    }

    fn record_popups(&mut self, ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let gestures = &mut self.gestures;
        gestures.new_node_ui.record(ui, stage);
        // The menu records every frame, as its popup's lifecycle depends on it.
        gestures.node_menu.record(ui, stage.ctx);
        gestures.tie_menu.record(ui, stage.ctx, &self.ties);
    }

    fn record_canvas(&mut self, ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let graph_ctx = stage.ctx;
        let geometry = &self.geometry;
        self.ties.rebuild(graph_ctx.view(), |wire| {
            WireSpan::of(geometry, graph_ctx, wire, WireForm::of(graph_ctx, wire))
        });
        let theme = graph_ctx.theme();
        let viewport = graph_ctx.camera();
        // The selection to paint: the live rubber-band preview while a band is in flight, else
        // the committed set. The preview stays out of the document, so no edit is recorded.
        let gestures = &mut self.gestures;
        let held = gestures.held_item();
        let pointer = match self.others {
            PointerClaim::Held => PointerClaim::Held,
            PointerClaim::Free => Gestures::pointer_claim([&*gestures]),
        };
        let selected = gestures.selection_ui.preview().map_or_else(
            || Selection::Committed(graph_ctx.selected()),
            Selection::swept,
        );

        // Outer canvas: covers the pane, paints the background and owns input routing for the bare
        // canvas. `DRAG` is the middle-button pan (left-drag is the rubber band), `SCROLL` pans
        // (zooms about the cursor under the command key), `PINCH` zooms about the cursor.
        //
        // `.clip_rect()` pins the inner subtree's `paint_rect`s to the outer rect: without it, at
        // high zoom one off-screen node panel's screen rect can dwarf the surface and trip
        // `Damage::Full` every pan/zoom tick.
        Panel::canvas()
            .id(canvas::outer_wid(graph_ctx.graph()))
            .size(SizeSpec::FILL)
            .sense(Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::PINCH)
            .clip_rect()
            .chrome(Chrome::new(theme.canvas.bg))
            .show(ui, |ui| {
                self.bg.draw(ui, graph_ctx.graph(), theme, viewport);
                let shown = graph_ctx.document().graphs.graph(graph_ctx.graph());
                if shown.is_empty() && shown.ghost_nodes().next().is_none() {
                    empty_hint::show(ui, graph_ctx.graph(), theme);
                }
                Panel::canvas()
                    .id(canvas::inner_wid(graph_ctx.graph()))
                    .size(SizeSpec::FILL)
                    .transform(TranslateScale::new(viewport.pan, viewport.zoom))
                    .show(ui, |ui| {
                        let cull = CullRegion::new(
                            ui.response_for(canvas::outer_wid(graph_ctx.graph()))
                                .layout_rect
                                .map(|rect| rect.size),
                            &viewport,
                            theme.elevation.card_reach(),
                        );
                        // Built outside the probe scope so both passes read the same refs.
                        let draw_ctx = DrawCtx {
                            graph_ctx,
                            geometry,
                            selected,
                            cull,
                            detail: DetailLevel::at(viewport.zoom, theme.font.body),
                            held,
                            pointer,
                        };
                        gestures.selection_ui.record(ui, draw_ctx);
                        {
                            let mut probe = gestures.breaker_ui.probe();
                            let mut tie_line = gestures.tie_ui.probe();
                            // One emphasis resolution for both wire families: any wire gesture
                            // fades the standing set.
                            let set = if gestures.wire_ui.in_flight()
                                || gestures.subscription_ui.in_flight()
                                || probe.is_active()
                                || tie_line.is_active()
                            {
                                WireSet::Faded
                            } else {
                                WireSet::Standing
                            };
                            let emphasis = WireEmphasis::resolve(theme.canvas.bg, set);
                            // Both renderers share these inputs. Event wires sit under the node
                            // bodies like data wires and share the breaker probe, so they are all
                            // cuttable.
                            let mut wires = WirePass {
                                draw_ctx,
                                probe: &mut probe,
                                tie_line: &mut tie_line,
                                lit: gestures.tie_menu.lit(),
                                emphasis: &emphasis,
                                ties: &self.ties,
                            };
                            // Under the live wires, so a live wire crossing a ghost reads whole.
                            wires.draw_ghost_wires(ui);
                            wires.draw_data_wires(ui);
                            wires.draw_event_wires(ui);
                            // Over the wires they gather, under the node bodies, which win a press
                            // over a band.
                            TiePass {
                                draw_ctx,
                                ties: &self.ties,
                                line: &mut tie_line,
                            }
                            .record(ui);
                            // Back-to-front by depth (`GraphView::paint_order`), so a clicked node
                            // raises.
                            self.node_ui.draw_all(
                                ui,
                                &mut NodePass {
                                    stage: stage.with(draw_ctx),
                                    probe: &mut probe,
                                },
                            );
                        }
                        gestures.breaker_ui.record(ui, draw_ctx);
                        gestures.tie_ui.record(ui, draw_ctx);
                        gestures.wire_ui.record(ui, draw_ctx);
                        gestures.subscription_ui.record(ui, draw_ctx);
                    });
            });
    }
}

#[cfg(test)]
pub(crate) mod test_internals;

#[cfg(test)]
mod tests {
    use scenarium::GraphId;

    use glam::UVec2;
    use palantir::Harness;

    use super::*;

    /// A zoom at the title level: 14 px body text lands at 5.6 px, under the legible 6.
    const TITLE_ZOOM: f32 = 0.4;

    /// A node keeps its size and port centers at the title level; words are laid out unpainted, so
    /// the geometry is the full level's at 1.
    #[test]
    fn a_node_keeps_its_size_and_ports_at_the_title_level() {
        use scenarium::PortId;

        use crate::core::document::internals::DocumentFixture;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
        use crate::gui::port_ref::PortRef;

        let mut h = CanvasHarness::new(DocumentFixture::probes(2));
        let (producer, consumer) = (h.node(0), h.node(1));
        let ports = [
            PortRef::output(producer, PortId::new(1)),
            PortRef::input(consumer, PortId::new(1)),
        ];
        let geometry = |h: &CanvasHarness| {
            let graph_ctx = h.ctx.graph_ctx();
            let rects = [producer, consumer].map(|node_id| {
                let pos = graph_ctx.node(node_id).unwrap().pos;
                h.graph_ui.geometry.node_world_rect(node_id, pos).unwrap()
            });
            let centers = ports.map(|port| {
                h.graph_ui
                    .geometry
                    .ports
                    .center(graph_ctx.view(), port)
                    .unwrap()
            });
            (rects, centers)
        };
        h.prime(2);
        let full = geometry(&h);
        assert_eq!(
            DetailLevel::at(TITLE_ZOOM, h.ctx.theme.font.body),
            DetailLevel::Title
        );
        h.document_mut().main_view.viewport.zoom = TITLE_ZOOM;
        h.prime(2);
        assert_eq!(geometry(&h), full);
    }

    /// At the title level a node's title field is laid out unpainted and listed nowhere, unless a
    /// field of it holds the focus, so a rename open while zooming out stays in sight.
    #[test]
    fn a_focused_node_keeps_its_words_at_the_title_level() {
        use crate::core::document::internals::DocumentFixture;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node = h.node(0);
        let rename = wid::rename(GraphId::Main, node);
        let listed = |h: &CanvasHarness| h.ui.widgets(None).iter().any(|w| w.id == rename);
        h.prime(2);
        assert!(listed(&h), "listed at the full level");

        h.document_mut().main_view.viewport.zoom = TITLE_ZOOM;
        h.prime(2);
        assert!(!listed(&h), "unpainted at the title level");

        h.document_mut().main_view.viewport.zoom = 1.0;
        h.prime(2);
        h.ui.double_click(rename);
        h.prime(2);
        assert!(h.ui.ui().is_focus_within(rename), "the rename field opened");
        h.document_mut().main_view.viewport.zoom = TITLE_ZOOM;
        h.prime(2);
        assert!(listed(&h), "the focused node keeps its words");
    }

    /// An empty graph says how to add a node, at the pane's center; a graph with a node says
    /// nothing.
    #[test]
    fn an_empty_graph_says_how_to_add_a_node() {
        use crate::core::document::internals::DocumentFixture;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut empty = CanvasHarness::new(DocumentFixture::default());
        empty.prime(2);
        let hint = empty.ui.rect(empty_hint::wid(GraphId::Main));
        let pane = empty.ui.rect(canvas::outer_wid(GraphId::Main)).unwrap();
        assert_eq!(hint.map(palantir::Rect::center), Some(pane.center()));

        let mut probe = CanvasHarness::new(DocumentFixture::probes(1));
        probe.prime(2);
        assert_eq!(probe.ui.rect(empty_hint::wid(GraphId::Main)), None);
    }

    /// A frame's input stage: a body click selects, as a click on the title does once, a right
    /// click opens the menu, a bare click selects nothing, a bare right click opens the palette,
    /// and a click past an open menu closes it.
    #[test]
    fn the_stage_acts_on_a_click_by_where_it_lands() {
        use palantir::PointerButton;
        use scenarium::NodeId;

        use crate::core::document::internals::DocumentFixture;
        use crate::core::document::item_id::ItemId;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        const BARE: Vec2 = Vec2::new(600.0, 600.0);

        fn click(
            h: &mut CanvasHarness,
            at: impl Into<palantir::Locator>,
            button: PointerButton,
        ) -> Vec<GraphIntent> {
            h.advance_past_double_click();
            h.ui.press(at, button);
            h.frame();
            h.ui.release(button);
            h.frame()
        }
        let fresh = || {
            let mut h = CanvasHarness::new(DocumentFixture::probes(2));
            h.prime(2);
            let node: NodeId = h.node(0);
            (h, node)
        };

        let (mut h, node) = fresh();
        let intents = click(&mut h, wid::body(GraphId::Main, node), PointerButton::Left);
        assert!(
            matches!(intents[0], GraphIntent::SetSelection { .. }),
            "{intents:?}"
        );

        let (mut h, node) = fresh();
        click(&mut h, wid::body(GraphId::Main, node), PointerButton::Right);
        assert!(
            h.graph_ui.gestures.node_menu.in_flight(),
            "the menu latched"
        );

        let (mut h, _) = fresh();
        let intents = click(&mut h, BARE, PointerButton::Left);
        assert!(intents.is_empty(), "nothing selected, nothing to clear");

        let (mut h, _) = fresh();
        click(&mut h, BARE, PointerButton::Right);
        assert!(h.graph_ui.gestures.new_node_ui.in_flight());

        let (mut h, node) = fresh();
        let title = wid::rename(GraphId::Main, node);
        let intents = click(&mut h, title, PointerButton::Left);
        assert!(
            matches!(
                &*intents,
                [GraphIntent::SetSelection { to }, GraphIntent::Raise { node_id }]
                    if *to == [ItemId::Node(node)].into_iter().collect() && *node_id == node
            ),
            "{intents:?}"
        );

        let (mut h, node) = fresh();
        click(&mut h, wid::body(GraphId::Main, node), PointerButton::Right);
        click(&mut h, BARE, PointerButton::Left);
        assert!(
            !h.graph_ui.gestures.node_menu.in_flight(),
            "the menu closed"
        );
    }

    /// A double click on an instance asks to enter its compound; on a func's node it enters
    /// nothing.
    #[test]
    fn a_double_click_on_an_instance_enters_its_compound() {
        use palantir::PointerButton;
        use scenarium::{Compound, CompoundId, InstancePath, Interface};

        use crate::core::document::internals::{DocumentFixture, insert_compound};
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut fixture = DocumentFixture::probes(1);
        let id = CompoundId::from_u128(1);
        insert_compound(
            &mut fixture.document,
            id,
            Compound::new("inner", Interface::default()),
        );
        let instance = fixture.add_instance(id);
        let plain = fixture.node(0);
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let double_click = |h: &mut CanvasHarness, node| {
            h.advance_past_double_click();
            for _ in 0..2 {
                h.ui.press(wid::body(GraphId::Main, node), PointerButton::Left);
                h.frame();
                h.ui.release(PointerButton::Left);
                h.frame();
            }
        };

        double_click(&mut h, instance);
        assert_eq!(h.entries, [(id, Some(InstancePath::new(&[instance])))]);
        double_click(&mut h, plain);
        assert!(h.entries.is_empty(), "{:?}", h.entries);
    }

    /// A settle lands a framing the record raised: a reset from zoom 2 moves the camera, once.
    #[test]
    fn a_settle_lands_a_framing_once() {
        use crate::core::document::internals::DocumentFixture;
        use crate::core::edit::document_request::DocumentRequest;
        use crate::gui::frame::pane_ask::PaneAsk;
        use crate::gui::frame::view_framing::ViewFraming;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        h.document_mut().main_view.viewport.zoom = 2.0;
        h.prime(2);
        h.graph_ui.ask(PaneAsk::Frame(ViewFraming::Actual));

        let settle = |h: &mut CanvasHarness| {
            let mut out = Requests::default();
            let ui = h.ui.ui_mut();
            let ctx = h.ctx.graph_ctx_on(ui.display());
            h.graph_ui.settle(ui, &mut Stage { ctx, out: &mut out });
            assert!(!out.owes_relayout());
            out
        };
        let mut out = settle(&mut h);
        let requests: Vec<_> = out.document().drain().collect();
        assert!(matches!(
            requests[..],
            [DocumentRequest::Graph {
                graph: GraphId::Main,
                intent: GraphIntent::SetViewport { .. },
                gesture: None,
            }],
        ));
        let mut again = settle(&mut h);
        assert_eq!(
            again.document().drain().count(),
            0,
            "the framing lands once"
        );
    }

    /// A pane answers a command's ask at its next input stage: Add Node opens the palette, Rename
    /// the title's editor, each once. An ask of a pane that then went away is dropped on its
    /// return, a framing kept.
    #[test]
    fn a_pane_answers_an_ask_once_and_drops_a_stale_one() {
        use palantir::EditableLabel;

        use crate::core::document::internals::DocumentFixture;
        use crate::gui::frame::pane_ask::PaneAsk;
        use crate::gui::frame::view_framing::ViewFraming;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node = h.node(0);
        h.prime(2);

        h.graph_ui.ask(PaneAsk::AddNode);
        h.frame();
        assert!(h.graph_ui.gestures.new_node_ui.in_flight(), "the palette");
        assert_eq!(h.graph_ui.ask, None, "answered once");
        h.ui.key(palantir::Key::Escape);
        h.frame();
        assert!(!h.graph_ui.gestures.new_node_ui.in_flight());

        h.graph_ui.ask(PaneAsk::Rename(node));
        h.frame();
        let title = wid::rename(GraphId::Main, node);
        assert!(
            EditableLabel::is_editing(h.ui.ui_mut(), title),
            "the editor"
        );
        assert_eq!(h.graph_ui.ask, None);

        // Away, as while the dock shows another tab, then back.
        let away = h.ui.ui_mut().record_frame_idx();
        for (ask, kept) in [
            (PaneAsk::AddNode, None),
            (PaneAsk::Paste, None),
            (PaneAsk::Rename(node), None),
            (
                PaneAsk::Frame(ViewFraming::Fit),
                Some(PaneAsk::Frame(ViewFraming::Fit)),
            ),
        ] {
            h.graph_ui.ask(ask);
            h.graph_ui.last_input_frame = Some(away.saturating_sub(2));
            h.graph_ui.open_pass(away, &mut Requests::default());
            assert_eq!(h.graph_ui.ask, kept, "{ask:?}");
        }
    }

    /// Rename of a node out of view brings its title to the pane's center, at the zoom it has, and
    /// opens its field in the same frame; of a node in view it leaves the camera.
    #[test]
    fn a_rename_brings_its_node_into_view() {
        use crate::core::document::internals::DocumentFixture;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node = h.node(0);
        h.prime(2);
        let rect = h.node_world_rect(node).unwrap();
        let pane = canvas::size(h.ui.ui_mut(), GraphId::Main).unwrap();
        let title = rect.min + Vec2::new(rect.size.w * 0.5, 0.0);
        for (from, to) in [
            (Vec2::ZERO, Vec2::ZERO),
            (Vec2::new(-6000.0, 0.0), pane * 0.5 - title),
        ] {
            h.document_mut().main_view.viewport.pan = from;
            h.prime(2);
            h.graph_ui.ask(PaneAsk::Rename(node));
            h.frame_applied();
            assert_eq!(
                h.document().main_view.viewport,
                Viewport { pan: to, zoom: 1.0 }
            );
            assert!(EditableLabel::is_editing(
                h.ui.ui_mut(),
                wid::rename(GraphId::Main, node)
            ));
            assert!(h.ui.rect(wid::body(GraphId::Main, node)).is_some());
            h.ui.key(palantir::Key::Enter);
            h.frame_applied();
        }
    }

    /// A paste lands under the pointer, or at the pane's center with the pointer outside it, read
    /// through the camera: a place `p` of the pane is `(p - pan) / zoom` of the canvas.
    #[test]
    fn a_paste_lands_where_the_pane_is_aimed() {
        use crate::core::clip::Clip;
        use crate::core::document::internals::DocumentFixture;
        use crate::core::document::item_id::ItemId;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let selection = [ItemId::Node(h.node(0))].into();
        let clip = Clip::copy(h.document(), GraphId::Main, &h.ctx.library, &selection).unwrap();
        h.ui.ui_mut().clipboard().set_text(&clip.to_text());
        h.document_mut().main_view.viewport = Viewport {
            pan: Vec2::new(10.0, 20.0),
            zoom: 2.0,
        };
        h.prime(2);
        let pasted = |h: &mut CanvasHarness| -> Vec<Vec2> {
            h.graph_ui.ask(PaneAsk::Paste);
            let raised = h.frame();
            assert_eq!(h.graph_ui.ask, None, "answered once");
            let added = raised.iter().filter_map(|intent| match intent {
                GraphIntent::AddNode { pos, .. } => Some(*pos),
                _ => None,
            });
            added.collect()
        };
        let pane = h.ui.rect(canvas::outer_wid(GraphId::Main)).unwrap();
        let middle = Vec2::new(pane.size.w, pane.size.h) * 0.5;
        assert_eq!(pasted(&mut h), [(middle - Vec2::new(10.0, 20.0)) / 2.0]);
        h.ui.hover(pane.min + Vec2::new(110.0, 220.0));
        assert_eq!(pasted(&mut h), [Vec2::new(50.0, 100.0)]);
    }

    /// The input stage runs only while the pane shows the graph, so the frame stamp tells the
    /// canvas it was away. Only a gap reads as an appearance. The repeat is the trap: a frame that
    /// owes a relayout records twice under one frame id, and reading that as an appearance would
    /// reset a drag mid-gesture.
    #[test]
    fn appearing_is_a_frame_gap_not_a_repeat_or_a_step() {
        let mut h = Harness::builder(UVec2::ONE).mono().build();
        let mut graph_ui = GraphUi::default();

        assert!(
            graph_ui.appearing(h.ui().record_frame_idx()),
            "a canvas that has never recorded is appearing"
        );
        assert!(
            !graph_ui.appearing(h.ui().record_frame_idx()),
            "a second pass of the same frame is the same appearance, not a new one"
        );

        h.frame(|_| {});
        assert!(
            !graph_ui.appearing(h.ui().record_frame_idx()),
            "the next consecutive frame is the steady state"
        );

        // Two frames the canvas sat out — the dock showed another tab.
        h.frame(|_| {});
        h.frame(|_| {});
        assert!(
            graph_ui.appearing(h.ui().record_frame_idx()),
            "a gap means it was away and is back"
        );
        assert!(
            !graph_ui.appearing(h.ui().record_frame_idx()),
            "and the reappearance is reported once, not per pass"
        );
    }
}
