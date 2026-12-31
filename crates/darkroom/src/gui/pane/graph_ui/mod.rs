//! The graph pane: the band over it, the pan/zoom canvas, and everything recorded on it.
//!
//! [`scene`] is what a pass reads, [`gesture`] turns drags and clicks into intents, [`draw`] draws
//! between the node bodies and [`node_ui`] is the body itself. [`canvas`] holds the two nested
//! canvases' ids and the coordinate space between them; [`handle`] gives what a pointer takes hold
//! of its rows.
//!
//! This file is [`GraphUi`]: the state the update writes and the record reads. What a record keeps
//! for the next one, and for the actions ahead of it, is [`CanvasScene`].

pub(crate) mod canvas;
pub(crate) mod canvas_bg;
pub(crate) mod canvas_ctx;
pub(crate) mod canvas_input;
pub(crate) mod canvas_scene;
pub(crate) mod draw;
pub(crate) mod draw_ctx;
pub(crate) mod empty_hint;
pub(crate) mod gesture;
pub(crate) mod handle;
pub(crate) mod node_ui;
pub(crate) mod pane_header;
pub(crate) mod probe;
pub(crate) mod scene;
pub(crate) mod selection;
pub(crate) mod wid;
mod zoom_bar;

use std::iter;

use glam::Vec2;
use palantir::{
    Canvas, Chrome, ClipMode, Configure, EditEnd, EditableLabel, Menu, Panel, Sense, Size,
    SizeSpec, TranslateScale,
};
use scenarium::{Binding, CompoundId, GraphId, InputPort, InputState};

use crate::core::document::tie::TieAngle;
use crate::core::document::viewport::Viewport;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::command::clip_commands;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::library_action::LibraryAction;
use crate::gui::frame::view_framing::ViewFraming;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_scene::CanvasScene;
use crate::gui::pane::graph_ui::draw::wire::{WireEmphasis, WirePass, WireSet};
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::aim::Aim;
use crate::gui::pane::graph_ui::gesture::gestures::{Gestures, HeldGesture, PointerClaim};
use crate::gui::pane::graph_ui::gesture::new_node_ui::Purpose;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_menu;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_widget::TiePass;
use crate::gui::pane::graph_ui::gesture::{breaker_ui, tie_ui};
use crate::gui::pane::graph_ui::pane_header::PaneHeader;
use crate::gui::pane::graph_ui::probe::breaker_probe::BreakerProbe;
use crate::gui::pane::graph_ui::probe::tie_probe::TieProbe;
use crate::gui::pane::graph_ui::scene::cull_region::CullRegion;
use crate::gui::pane::graph_ui::scene::detail_level::DetailLevel;
use crate::gui::pane::graph_ui::selection::Selection;
use crate::gui::stage::Stage;
use crate::gui::ui_action::{Ui, UiAction};

/// The graph pane's UI state: the gestures in flight, the menus, a framing that waits for its
/// layout and what the header asks of the library.
///
/// One per graph a tab shows; two can be on screen, so what one key or pointer does across panes is
/// `MainWindow`'s.
#[derive(Default, Debug)]
pub(crate) struct GraphUi {
    pub(crate) gestures: Gestures,
    /// A framing a command asked for, until the pane and its nodes have a size. The last one asked
    /// wins.
    framing: Option<ViewFraming>,
    header: PaneHeader,
}

impl GraphUi {
    /// Do what a chip of the band over the canvas asked of the library.
    pub(crate) fn answer_library(
        &mut self,
        compound: CompoundId,
        action: LibraryAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        self.header.library.answer(compound, action, stage);
    }

    /// Do what a row over the canvas, or a command, asked. Where the canvas has not recorded, or its
    /// tab is behind another, nothing opens on it. `others` is what the other panes hold: beside a
    /// gesture that holds the pointer a second button selects, opens and starts nothing.
    pub(crate) fn answer(
        &mut self,
        action: CanvasAction,
        others: PointerClaim,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        let graph_ctx = stage.ctx;
        let graph = graph_ctx.graph();
        let canvas = CanvasCtx::of(stage.window, graph_ctx);
        let may_act = self.gestures.may_act(others);
        let gestures = &mut self.gestures;
        match action {
            CanvasAction::Frame(framing) => {
                self.framing = Some(framing);
                self.land_framing(stage);
            }
            CanvasAction::AddNode { at } => {
                if let Some(ctx) = canvas {
                    let aim = Aim::of(ctx, at);
                    gestures.new_node_ui.open(Purpose::Add, aim, stage);
                }
            }
            CanvasAction::Replace { node_id, at } => {
                if let Some(ctx) = canvas
                    && graph_ctx.contains(node_id)
                {
                    let (purpose, aim) = (Purpose::Replace(node_id), Aim::of(ctx, at));
                    gestures.new_node_ui.open(purpose, aim, stage);
                }
            }
            CanvasAction::Paste { at } => {
                stage.commands.paste_text(move |text| UiAction::Canvas {
                    graph,
                    action: CanvasAction::PasteText { text, at },
                });
            }
            CanvasAction::PasteText { text, at } => {
                if let Some(ctx) = canvas {
                    clip_commands::paste(&text, graph_ctx, Aim::of(ctx, at).world, stage.out);
                }
            }
            CanvasAction::Rename(node_id) => {
                if let Some(node) = graph_ctx.node(node_id) {
                    if let Some(to) = canvas.and_then(|ctx| camera_showing(ctx, node)) {
                        stage.out.push_graph(graph, GraphIntent::SetViewport { to });
                    }
                    EditableLabel::start_editing(stage.commands, wid::rename(graph, node_id));
                }
            }
            CanvasAction::Drag { grip, drag } => {
                if let Some(ctx) = canvas {
                    gestures.drag(grip, drag, others, &mut stage.with(ctx));
                }
            }
            CanvasAction::Scroll(scroll) => {
                if let Some(ctx) = canvas {
                    gestures.camera.scroll(scroll, ctx, stage.out);
                }
            }
            CanvasAction::Click { on, button, click } if may_act => {
                if let Some(ctx) = canvas {
                    gestures.click(on, button, click, &mut stage.with(ctx));
                }
            }
            CanvasAction::Select { item, mode } if may_act => {
                if graph_ctx.view().holds(item) {
                    let selected = GraphIntent::click(mode, graph_ctx.selected(), item);
                    stage.out.extend_graph(graph, selected);
                }
            }
            CanvasAction::ToggleBinding(port) if may_act => {
                stage
                    .out
                    .extend_graph(graph, toggled_binding(graph_ctx, port));
            }
            CanvasAction::ClearConsumers(output) if may_act => {
                stage.out.extend_graph(
                    graph,
                    graph_ctx
                        .wires()
                        .filter(|(_, producer)| *producer == output)
                        .map(|(consumer, _)| GraphIntent::set_input(consumer, None)),
                );
            }
            CanvasAction::FreeAngle(tie) if may_act => {
                if graph_ctx.view().ties.contains_key(&tie) {
                    let angle = TieAngle::Auto;
                    stage
                        .out
                        .push_graph(graph, GraphIntent::SetTieAngle { tie, angle });
                }
            }
            CanvasAction::OpenPortMenu { menu, at } if may_act => {
                Menu::open_at(stage.commands, menu, at);
            }
            CanvasAction::Click { .. }
            | CanvasAction::Select { .. }
            | CanvasAction::ToggleBinding(_)
            | CanvasAction::ClearConsumers(_)
            | CanvasAction::FreeAngle(_)
            | CanvasAction::OpenPortMenu { .. } => {}
            CanvasAction::Search(query) => {
                gestures.new_node_ui.search(query, stage);
            }
            CanvasAction::PaletteKey(key) => gestures.new_node_ui.walk(key, stage.commands),
            CanvasAction::PalettePointer(at) => gestures.new_node_ui.point(at, stage.window),
            CanvasAction::PickCategory(idx) => gestures.new_node_ui.pick_category(idx, stage),
            CanvasAction::EndSearch(end) => {
                if end == EditEnd::Submitted {
                    gestures.new_node_ui.submit(stage);
                }
            }
            CanvasAction::PickNode(idx) => {
                gestures.new_node_ui.pick(idx, stage);
            }
        }
    }

    /// Lands a pending framing once the canvas has a size, and its nodes where the framing reads
    /// them. A pane just opened has neither until it records.
    pub(crate) fn land_framing(&mut self, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let graph_ctx = stage.ctx;
        if let Some(framing) = self.framing
            && let Some(ctx) = CanvasCtx::of(stage.window, graph_ctx)
            && (!framing.reads_nodes() || ctx.scene().has_measured(graph_ctx))
        {
            self.framing = None;
            let camera = framing.camera(ctx.pane_size(), graph_ctx, ctx.scene().geometry());
            let moved = camera.map(|to| GraphIntent::SetViewport { to });
            stage.out.extend_graph(graph_ctx.graph(), moved);
        }
    }

    /// The state of a pane the window keeps none of yet. It closes each menu open on the canvas and
    /// its items: a document reopened keeps their ids, and such a menu was opened over the old one.
    pub(crate) fn open(stage: &mut Stage<'_, GraphCtx<'_>>) -> Self {
        let (graph, view) = (stage.ctx.graph(), stage.ctx.view());
        let nodes = stage
            .ctx
            .body()
            .iter()
            .map(|node| wid::body(graph, node.node_id));
        let ties = view.ties.keys().map(|&tie| wid::tie_body(graph, tie));
        for trigger in iter::once(canvas::outer_wid(graph))
            .chain(nodes)
            .chain(ties)
        {
            if Menu::is_open(stage.window, trigger) {
                Menu::close(stage.commands, trigger);
            }
        }
        Self::default()
    }

    /// Follow the document the frame's actions left, ahead of the record.
    pub(crate) fn settle(&mut self, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let graph_ctx = stage.ctx;
        let canvas = CanvasCtx::of(stage.window, graph_ctx);
        self.gestures.settle(graph_ctx, canvas, stage.out);
        if let GraphId::Compound(compound) = graph_ctx.graph() {
            self.header.library.settle(graph_ctx, compound);
        }
    }

    /// Records one graph pane: its popups, the canvas and the bars over it, scoped to `graph_ctx`,
    /// with what it reads off the layout kept in `scene`.
    pub(crate) fn record(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>, scene: &mut CanvasScene) {
        scene.open_pass(ui, graph_ctx);
        self.gestures.mark_snap(&mut scene.geometry);
        let pane = ui.tracked_size(canvas::outer_wid(graph_ctx.graph()));
        // A framing that waited for this layout shows in this very pass, and the update ahead of the
        // next frame writes it.
        let mut shown = graph_ctx;
        if let Some(framing) = self.framing {
            ui.request_repaint();
            if let Some(pane) = pane
                && let Some(camera) = framing.camera(Vec2::from(pane), graph_ctx, &scene.geometry)
            {
                shown = graph_ctx.with_camera(camera.landed(ui.display()));
            }
        }
        let graph_ctx = shown;
        scene.draw_through(graph_ctx);

        self.gestures.new_node_ui.record(ui, graph_ctx);
        scene.lit = tie_menu::show(ui, graph_ctx, &scene.ties);
        // The bars record after the canvas, so they hit-test above it.
        Panel::zstack()
            .id_salt("graph_pane")
            .size(SizeSpec::FILL)
            .show(ui, |ui| {
                self.record_canvas(ui, graph_ctx, scene, pane);
                if let GraphId::Compound(compound) = graph_ctx.graph() {
                    self.header.show(ui, graph_ctx, compound);
                }
                zoom_bar::show(ui, graph_ctx);
            });
    }

    /// `pane` is the canvas's size as last laid out.
    fn record_canvas(
        &self,
        ui: &mut Ui,
        graph_ctx: GraphCtx<'_>,
        scene: &mut CanvasScene,
        pane: Option<Size>,
    ) {
        let CanvasScene {
            geometry,
            ties,
            cut,
            tied,
            lit,
            bg,
            node_ui,
            ..
        } = scene;
        let (geometry, ties) = (&*geometry, &*ties);
        let theme = graph_ctx.theme();
        let viewport = graph_ctx.camera();
        let held = self.gestures.held();
        // The selection to paint: the live rubber-band preview while a band is in flight, else
        // the committed set. The preview stays out of the document, so no edit is recorded.
        let selected = match held {
            Some(HeldGesture::Band(band)) => Selection::swept(band.preview()),
            _ => Selection::Committed(graph_ctx.selected()),
        };

        // Outer canvas: covers the pane, paints the background and owns input routing for the bare
        // canvas. `DRAG` is the middle-button pan (left-drag is the rubber band), `SCROLL` pans
        // (zooms about the cursor under the command key), `PINCH` zooms about the cursor.
        //
        // The rect clip pins the inner subtree's `paint_rect`s to the outer rect: without it, at
        // high zoom one off-screen node panel's screen rect can dwarf the surface and trip
        // `Damage::Full` every pan/zoom tick.
        let outer = Canvas::new()
            .id(canvas::outer_wid(graph_ctx.graph()))
            .size(SizeSpec::FILL)
            .sense(Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::PINCH)
            .clip(ClipMode::Rect)
            .chrome(Chrome::new(theme.canvas.bg))
            .show(ui, |canvas| {
                let ui = canvas.ui();
                if let Some(pane) = pane {
                    bg.draw(ui, graph_ctx, pane);
                    let shown = graph_ctx.body();
                    if shown.is_empty() && shown.ghost_nodes().next().is_none() {
                        empty_hint::show(ui, graph_ctx.graph(), theme, pane);
                    }
                }
                Canvas::new()
                    .id(canvas::inner_wid(graph_ctx.graph()))
                    .size(SizeSpec::FILL)
                    .transform(TranslateScale::new(viewport.pan, viewport.zoom))
                    .show(ui, |canvas| {
                        // Built outside the probe scope so both passes read the same refs.
                        let draw_ctx = DrawCtx {
                            graph_ctx,
                            geometry,
                            selected,
                            cull: CullRegion::new(pane, &viewport, theme.elevation.card_reach()),
                            detail: DetailLevel::at(viewport.zoom, theme.font.body),
                            held: self.gestures.held_item(),
                        };
                        if let Some(HeldGesture::Band(band)) = held {
                            band.record(canvas.ui(), draw_ctx);
                        }
                        let (scribble, line) = match held {
                            Some(HeldGesture::Cut(scribble)) => (Some(scribble), None),
                            Some(HeldGesture::Tie(line)) => (None, Some(line)),
                            _ => (None, None),
                        };
                        let mut probe = BreakerProbe::new(scribble, cut);
                        let mut tie_line = TieProbe::new(line, tied);
                        // One emphasis resolution for both wire families: any wire gesture fades the
                        // standing set.
                        let set = match held {
                            Some(
                                HeldGesture::Wire(_)
                                | HeldGesture::Event(_)
                                | HeldGesture::Cut(_)
                                | HeldGesture::Tie(_),
                            ) => WireSet::Faded,
                            _ => WireSet::Standing,
                        };
                        let emphasis = WireEmphasis::resolve(theme.canvas.bg, set);
                        // Both renderers share these inputs. Event wires sit under the node bodies
                        // like data wires and share the breaker probe, so they are all cuttable.
                        let mut wires = WirePass {
                            draw_ctx,
                            probe: &mut probe,
                            tie_line: &mut tie_line,
                            lit: *lit,
                            emphasis: &emphasis,
                            ties,
                        };
                        // Under the live wires, so a live wire crossing a ghost reads whole.
                        let ui = canvas.ui();
                        wires.draw_ghost_wires(ui);
                        wires.draw_data_wires(ui);
                        wires.draw_event_wires(ui);
                        // Over the wires they gather, under the node bodies, which win a press over
                        // a band.
                        TiePass {
                            draw_ctx,
                            ties,
                            line: &mut tie_line,
                        }
                        .record(canvas);
                        // Back-to-front by depth (`GraphView::paint_order`), so a clicked node
                        // raises.
                        node_ui.draw_all(canvas, draw_ctx, &mut probe);
                        let ui = canvas.ui();
                        match held {
                            Some(HeldGesture::Cut(scribble)) => {
                                breaker_ui::record(scribble, ui, draw_ctx);
                            }
                            Some(HeldGesture::Tie(line)) => {
                                tie_ui::record(line, tied, ui, draw_ctx);
                            }
                            Some(HeldGesture::Wire(wire)) => wire.record(ui, draw_ctx),
                            Some(HeldGesture::Event(wire)) => wire.record(ui, draw_ctx),
                            Some(
                                HeldGesture::Band(_) | HeldGesture::Group(_) | HeldGesture::Knob(_),
                            )
                            | None => {}
                        }
                    });
            })
            .response;
        handle::canvas(ui, outer, graph_ctx.graph());
    }
}

/// The camera with the title of `node` at the pane's center, at the zoom it has; `None` for one in
/// view. A field opens only on a node that records, and a command its node is out of view of moves
/// the camera to it, as focusing an element of a page scrolls it into view
/// ([`focus()`](https://developer.mozilla.org/en-US/docs/Web/API/HTMLElement/focus)).
fn camera_showing(ctx: CanvasCtx<'_>, node: NodeCtx<'_>) -> Option<Viewport> {
    let (camera, pane) = (ctx.graph_ctx().camera(), ctx.pane_size());
    let title = ctx
        .scene()
        .geometry()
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

/// Clears what `port` holds, a ghost included, or gives a bare one its default constant, where it
/// takes one.
fn toggled_binding(graph_ctx: GraphCtx<'_>, port: InputPort) -> Option<GraphIntent> {
    let node = graph_ctx.node(port.node_id)?;
    match graph_ctx.body().input_state(port) {
        InputState::Unbound => {
            let default = node.input(port.port)?.default()?;
            Some(GraphIntent::set_input(port, Binding::Const(default)))
        }
        InputState::Live(_) | InputState::Ghost(_) => Some(GraphIntent::set_input(port, None)),
    }
}

#[cfg(test)]
pub(crate) mod test_internals;

#[cfg(test)]
mod tests {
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
                h.geometry().node_world_rect(node_id, pos).unwrap()
            });
            let centers =
                ports.map(|port| h.geometry().ports.center(graph_ctx.view(), port).unwrap());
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
        assert!(
            h.ui.window().is_focus_within(rename),
            "the rename field opened"
        );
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

    /// A body click selects, as a click on the title does once, a right
    /// click opens the menu, a bare click selects nothing, a bare right click opens the palette,
    /// and a click past an open menu closes it.
    #[test]
    fn a_click_acts_by_where_it_lands() {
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
            h.menu_open(wid::body(GraphId::Main, node)),
            "the menu latched"
        );

        let (mut h, _) = fresh();
        let intents = click(&mut h, BARE, PointerButton::Left);
        assert!(intents.is_empty(), "nothing selected, nothing to clear");

        let (mut h, _) = fresh();
        click(&mut h, BARE, PointerButton::Right);
        assert!(h.palette_open());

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
            !h.menu_open(wid::body(GraphId::Main, node)),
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

    /// A framing asked of a canvas yet to record waits for its layout: the frame that first shows the
    /// canvas draws through it, the next update writes it, and it lands once. On a canvas laid out it
    /// lands in the update that asks. The one probe fits at 1:1, its center at the pane's.
    #[test]
    fn a_framing_waits_for_the_layout_and_lands_once() {
        use crate::core::document::internals::DocumentFixture;
        use crate::gui::frame::canvas_action::CanvasAction;
        use crate::gui::frame::view_framing::ViewFraming;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let camera = |h: &CanvasHarness| h.document().main_view.viewport;
        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let stored = camera(&h);
        h.asks.push(CanvasAction::Frame(ViewFraming::Fit));
        h.frame_applied();
        let node = h.node(0);
        let world = h.node_world_rect(node).unwrap().center();
        let fit = Viewport {
            pan: h.pane_size() * 0.5 - world,
            zoom: 1.0,
        };
        assert_eq!(camera(&h), stored, "the document waits");
        let drawn = h.scene().camera();
        assert_eq!(drawn.zoom, 1.0);
        // Landed on whole pixels.
        assert!(
            (drawn.pan - fit.pan).abs().max_element() <= 0.5,
            "{drawn:?}"
        );
        h.frame_applied();
        assert_eq!(camera(&h), fit);

        let doubled = Viewport { zoom: 2.0, ..fit };
        h.document_mut().main_view.viewport = doubled;
        h.frame_applied();
        assert_eq!(camera(&h), doubled, "the framing landed once");
        h.asks.push(CanvasAction::Frame(ViewFraming::Fit));
        h.frame_applied();
        assert_eq!(camera(&h), fit, "in the frame that asks");
    }

    /// A pane answers a command's ask at once: Add Node opens the palette, Rename the title's editor.
    #[test]
    fn a_pane_answers_an_ask_at_once() {
        use palantir::EditableLabel;

        use crate::core::document::internals::DocumentFixture;
        use crate::gui::frame::canvas_action::CanvasAction;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node = h.node(0);
        h.prime(2);

        h.asks.push(CanvasAction::AddNode { at: None });
        h.frame();
        assert!(h.palette_open(), "the palette");
        h.ui.key(palantir::Key::Escape);
        h.frame();
        assert!(!h.palette_open());

        h.asks.push(CanvasAction::Rename(node));
        h.frame();
        let title = wid::rename(GraphId::Main, node);
        assert!(
            EditableLabel::is_editing(h.ui.window(), title),
            "the editor"
        );
    }

    /// Rename of a node out of view brings its title to the pane's center, at the zoom it has, and
    /// opens its field in the same frame; of a node in view it leaves the camera.
    #[test]
    fn a_rename_brings_its_node_into_view() {
        use crate::core::document::internals::DocumentFixture;
        use crate::gui::frame::canvas_action::CanvasAction;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let node = h.node(0);
        h.prime(2);
        let rect = h.node_world_rect(node).unwrap();
        let pane = h.pane_size();
        let title = rect.min + Vec2::new(rect.size.w * 0.5, 0.0);
        for (from, to) in [
            (Vec2::ZERO, Vec2::ZERO),
            (Vec2::new(-6000.0, 0.0), pane * 0.5 - title),
        ] {
            h.document_mut().main_view.viewport.pan = from;
            h.prime(2);
            h.asks.push(CanvasAction::Rename(node));
            h.frame_applied();
            assert_eq!(
                h.document().main_view.viewport,
                Viewport { pan: to, zoom: 1.0 }
            );
            assert!(EditableLabel::is_editing(
                h.ui.window(),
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
        use crate::gui::frame::canvas_action::CanvasAction;
        use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

        let mut h = CanvasHarness::new(DocumentFixture::probes(1));
        let selection = [ItemId::Node(h.node(0))].into();
        let clip = Clip::copy(h.document(), GraphId::Main, &h.ctx.library, &selection).unwrap();
        let text = clip.to_text();
        h.document_mut().main_view.viewport = Viewport {
            pan: Vec2::new(10.0, 20.0),
            zoom: 2.0,
        };
        h.prime(2);
        let pasted = |h: &mut CanvasHarness, at| -> Vec<Vec2> {
            let text = text.clone();
            h.asks.push(CanvasAction::PasteText { text, at });
            let raised = h.frame();
            let added = raised.iter().filter_map(|intent| match intent {
                GraphIntent::AddNode { pos, .. } => Some(*pos),
                _ => None,
            });
            added.collect()
        };
        let pane = h.ui.rect(canvas::outer_wid(GraphId::Main)).unwrap();
        let middle = Vec2::new(pane.size.w, pane.size.h) * 0.5;
        let center = (middle - Vec2::new(10.0, 20.0)) / 2.0;
        assert_eq!(pasted(&mut h, None), [center]);
        let over = pane.min + Vec2::new(110.0, 220.0);
        assert_eq!(pasted(&mut h, Some(over)), [Vec2::new(50.0, 100.0)]);
        let outside = pane.max() + Vec2::ONE;
        assert_eq!(pasted(&mut h, Some(outside)), [center]);
    }
}
