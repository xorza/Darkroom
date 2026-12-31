//! The canvas a test drives real input at: a [`Harness`] surface, the [`GraphUi`] recorded onto
//! it, and the document both read.
//!
//! A frame runs what `MainWindow` runs: the update answers the actions and settles, then the record
//! shows, so a test never exercises a frame the app never performs.

use std::cell::Cell;
use std::{iter, mem, vec};

use glam::{UVec2, Vec2};
use palantir::Recording;
use palantir::{App, Commands, Frame, Key, Modifiers, SizeSpec, Window, WindowSettings};
use palantir::{Configure, DockOperation, Menu, Panel, Rect, SystemScale, WidgetId};
use scenarium::{CompoundId, GraphId, InstancePath, Interface, NodeId, ProgramId};

use crate::core::document::Document;
use crate::core::document::internals::DocumentFixture;
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::open_document::EditSource;
use crate::gui::command::Availability;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::requests::Requests;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::test_internals::GraphCtxFixture;
use crate::gui::pane::graph_ui::GraphUi;
use crate::gui::pane::graph_ui::canvas_scene::{CanvasScene, CanvasScenes};
use crate::gui::pane::graph_ui::gesture::gestures::PointerClaim;
use crate::gui::pane::graph_ui::gesture::preview_drag::PreviewSpawn;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::{canvas, wid};
use crate::gui::port_ref::PortRef;
use crate::gui::stage::Stage;
use crate::gui::ui_action::UiAction;
use crate::gui::ui_action::test_internals::{self, Harness};

/// Assert that `actual` is `expected` but for rounding: a few steps of an `f32` of the wire tests' size.
pub(crate) fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "expected ~{expected}, got {actual}"
    );
}

/// Surface every canvas test records at unless it is about size, wide enough for
/// [`DocumentFixture`]'s row of nodes.
const SURFACE: UVec2 = UVec2::new(1200, 800);

/// How far down from the anchor [`menu_rows`] sweeps, how far in from its left edge, and how fine
/// its step: the sweep clears the whole menu, an instance's longest, and the step is finer than
/// its thinnest band (a separator).
const PROBE_DEPTH: f32 = 480.0;
const PROBE_INSET: f32 = 20.0;
const PROBE_STEP: f32 = 2.0;

#[derive(Debug)]
pub(crate) struct CanvasHarness {
    pub(crate) ui: Harness,
    pub(crate) window: WindowSettings,
    pub(crate) graph_ui: GraphUi,
    /// The document the canvas draws and the context it resolves through, which a test can edit
    /// between frames, as an undo edits it under a running gesture.
    pub(crate) ctx: GraphCtxFixture,
    /// What the next frame asks of the pane, ahead of the actions of its rows.
    pub(crate) asks: Vec<CanvasAction>,
    /// The held gesture of each edit the last [`Self::frame`] raised as part of one.
    pub(crate) gestures: Vec<GestureId>,
    /// The app commands the last [`Self::frame`] raised, apart from the intents it returns.
    pub(crate) commands: Vec<AppCommand>,
    /// The view ops the last [`Self::frame`] raised: a viewer tab for a clicked preview card.
    pub(crate) view_ops: Vec<DockOperation<TabRef>>,
    /// The compound panes the last [`Self::frame`] asked to enter, each with its instance.
    pub(crate) entries: Vec<(CompoundId, Option<InstancePath>)>,
    pub(crate) compound_edits: Vec<CompoundIntent>,
    pub(crate) shows: Vec<TabRef>,
    pub(crate) viewed: Vec<ProgramId>,
}

impl CanvasHarness {
    /// [`SURFACE`] with mono metrics, which a canvas test wants unless it is about measured text or
    /// the surface itself. Takes a [`DocumentFixture`] or anything that converts into one.
    pub(crate) fn new(fixture: impl Into<DocumentFixture>) -> Self {
        Self::over(test_internals::mono_harness(SURFACE), fixture)
    }

    pub(crate) fn sized(fixture: impl Into<DocumentFixture>, surface: UVec2) -> Self {
        Self::over(test_internals::mono_harness(surface), fixture)
    }

    /// [`SURFACE`], still mono, on a display at `scale`, for tests about where the canvas lands on
    /// physical pixels.
    pub(crate) fn scaled(fixture: impl Into<DocumentFixture>, scale: SystemScale) -> Self {
        Self::over(
            palantir::Harness::builder(SURFACE)
                .actions()
                .mono()
                .system_scale(scale)
                .build(),
            fixture,
        )
    }

    pub(crate) fn shaping_text(fixture: impl Into<DocumentFixture>, surface: UVec2) -> Self {
        Self::over(test_internals::harness(surface), fixture)
    }

    fn over(ui: Harness, fixture: impl Into<DocumentFixture>) -> Self {
        Self {
            ui,
            window: WindowSettings::default(),
            graph_ui: GraphUi::default(),
            ctx: GraphCtxFixture::over(fixture),
            asks: Vec::new(),
            gestures: Vec::new(),
            commands: Vec::new(),
            view_ops: Vec::new(),
            entries: Vec::new(),
            compound_edits: Vec::new(),
            shows: Vec::new(),
            viewed: Vec::new(),
        }
    }

    /// One canvas frame in the order `MainWindow` runs its phases, returning the graph intents it
    /// raised. App commands land in [`Self::commands`], view ops in [`Self::view_ops`].
    pub(crate) fn frame(&mut self) -> Vec<GraphIntent> {
        let Self {
            ui,
            window,
            graph_ui,
            ctx,
            asks,
            gestures,
            commands,
            view_ops,
            entries,
            compound_edits,
            shows,
            viewed,
        } = self;
        let mut frame = CanvasFrame::new(window, graph_ui, ctx, asks, AppliesIntents::No);
        ui.frame_app(&mut frame);
        let mut out = frame.finish(ui);
        gestures.clear();
        view_ops.clear();
        entries.clear();
        compound_edits.clear();
        shows.clear();
        viewed.clear();
        let mut intents: Vec<GraphIntent> = Vec::new();
        for request in out.document().drain() {
            match request {
                // A test reads what a gesture raised: a cancel by the move it falls back on.
                DocumentRequest::Graph {
                    intent, gesture, ..
                } => {
                    gestures.extend(gesture);
                    intents.push(intent);
                }
                DocumentRequest::Cancel { otherwise, .. } => intents.push(otherwise),
                DocumentRequest::Plan { plan, .. } => {
                    compound_edits.extend(plan.compound_edits().cloned());
                    intents.extend(plan.graph_edits().map(|(_, intent)| intent.clone()));
                }
                DocumentRequest::View(op) => view_ops.push(op),
                DocumentRequest::Enter { compound, through } => entries.push((compound, through)),
                DocumentRequest::Compound(intent) => compound_edits.push(intent),
                DocumentRequest::Show(tab) => shows.push(tab),
                DocumentRequest::ViewNode(program_id) => viewed.push(program_id),
                request @ (DocumentRequest::StretchView { .. } | DocumentRequest::Fill(_)) => {
                    unreachable!("no canvas test raises {request:?}")
                }
            }
        }
        commands.clear();
        commands.extend(iter::from_fn(|| out.pop_app()));
        intents
    }

    /// One canvas frame as the window runs it: the actions, their graph intents applied to the
    /// document, then the record, which reads the document they left. [`Self::frame`] hands its
    /// intents back unapplied instead, so a test reads exactly what a gesture raised.
    pub(crate) fn frame_applied(&mut self) {
        let Self {
            ui,
            window,
            graph_ui,
            ctx,
            asks,
            ..
        } = self;
        let mut frame = CanvasFrame::new(window, graph_ui, ctx, asks, AppliesIntents::Yes);
        ui.frame_app(&mut frame);
        let _ = frame.finish(ui);
    }

    /// `n` frames whose intents are discarded. Two is the minimum before reading geometry: one to
    /// lay out, one for the caches the passes read.
    pub(crate) fn prime(&mut self, n: u32) {
        for _ in 0..n {
            let _ = self.frame();
        }
    }

    /// Lets the double-click interval lapse, so the next press opens a fresh click. Records no
    /// frame: a press is stamped when it arrives.
    pub(crate) fn advance_past_double_click(&mut self) {
        self.ui.advance_past_double_click();
    }

    /// One frame that is allowed to be paint-only (a focused `TextEdit`'s caret blink wake is
    /// enough), reporting whether a record pass ran. [`Self::frame`] panics on those.
    pub(crate) fn try_frame(&mut self) -> bool {
        let Self {
            ui,
            window,
            graph_ui,
            ctx,
            asks,
            ..
        } = self;
        let mut frame = CanvasFrame::new(window, graph_ui, ctx, asks, AppliesIntents::No);
        ui.frame_app(&mut frame);
        frame.recorded_at.get() == Some(ui.window().render_frame_idx())
    }

    pub(crate) fn document(&self) -> &Document {
        self.ctx.open.document()
    }

    /// The document, to edit between frames, as an undo moving a node under a live gesture does.
    pub(crate) fn document_mut(&mut self) -> &mut Document {
        self.ctx.open.document_mut()
    }

    pub(crate) fn node(&self, i: usize) -> NodeId {
        self.ctx.node(i)
    }

    /// Gives compound `id` the interface `to` under whatever is in flight, as an undo or a library
    /// update does.
    pub(crate) fn redefine(&mut self, id: CompoundId, to: Interface) {
        let to = Box::new(to);
        let edit = DocumentRequest::Compound(CompoundIntent::SetInterface { id, to });
        let _facts = self
            .ctx
            .open
            .commit([edit], &self.ctx.library, EditSource::App);
    }

    /// Applies `intent` to the main graph behind the canvas's back, as an undo or a dialog does.
    pub(crate) fn edit(&mut self, intent: GraphIntent) {
        let edit = DocumentRequest::edit(GraphId::Main, intent);
        let _facts = self
            .ctx
            .open
            .commit([edit], &self.ctx.library, EditSource::App);
    }

    /// Whether the menu of the widget `trigger` is open.
    pub(crate) fn menu_open(&self, trigger: WidgetId) -> bool {
        Menu::is_open(self.ui.window(), trigger)
    }

    /// Whether the new-node palette, the main canvas's menu, is open.
    pub(crate) fn palette_open(&self) -> bool {
        self.menu_open(canvas::outer_wid(GraphId::Main))
    }

    /// The clickable rows of the canvas menu open at `anchor`, top to bottom.
    ///
    /// The menus leave their rows on ids derived from the call site, which a test cannot name, so
    /// it sweeps a vertical line down the open popup and keeps every widget it lands on. The
    /// popup's panel shows through the padding, gaps and separators, so it is the one widget the
    /// sweep meets repeatedly, and its first and last sightings bracket exactly the rows.
    pub(crate) fn menu_rows(&self, anchor: Vec2) -> Vec<WidgetId> {
        let mut runs: Vec<WidgetId> = Vec::new();
        let mut y = anchor.y;
        while y < anchor.y + PROBE_DEPTH {
            if let Some(wid) = self.ui.hit_at(Vec2::new(anchor.x + PROBE_INSET, y))
                && runs.last() != Some(&wid)
            {
                runs.push(wid);
            }
            y += PROBE_STEP;
        }
        let sightings = |wid: &WidgetId| runs.iter().filter(|other| *other == wid).count();
        let panel = *runs
            .iter()
            .max_by_key(|wid| sightings(wid))
            .expect("the sweep crossed the open menu");
        let first = runs.iter().position(|wid| *wid == panel).unwrap();
        let last = runs.iter().rposition(|wid| *wid == panel).unwrap();
        runs[first..last]
            .iter()
            .copied()
            .filter(|wid| *wid != panel)
            .collect()
    }

    /// Where `node_id`'s body last painted, post-transform: the rect a pointer aimed at the node
    /// has to land in.
    pub(crate) fn node_rect(&self, node_id: NodeId) -> Rect {
        self.ui
            .rect(wid::body(GraphId::Main, node_id))
            .unwrap_or_else(|| panic!("{node_id:?} recorded no body — was the frame primed?"))
    }

    /// The point a press grabs `node_id`'s body at: the middle of its footer, past the run status
    /// at its left. The body's own center can land on a port row's field.
    pub(crate) fn node_center(&self, node_id: NodeId) -> Vec2 {
        self.ui
            .rect(wid::footer(GraphId::Main, node_id))
            .expect("the widget shows")
            .center()
    }

    /// The point a wire drag leaves `port` from, or lands on: the snap scan tests the
    /// post-transform rect.
    pub(crate) fn port_center(&self, port: PortRef) -> Vec2 {
        self.ui
            .rect(wid::port_circle(GraphId::Main, port))
            .expect("the widget shows")
            .center()
    }

    /// Where the canvas draws the world point `world`, on screen: the band above the canvas moves
    /// it off the window's top.
    pub(crate) fn screen(&self, world: Vec2) -> Vec2 {
        let origin = self
            .ui
            .rect(canvas::outer_wid(GraphId::Main))
            .expect("the canvas recorded")
            .min;
        origin + self.ctx.graph_ctx().camera().pan + world * self.ctx.graph_ctx().camera().zoom
    }

    /// What the last record kept of the canvas.
    pub(crate) fn scene(&self) -> &CanvasScene {
        CanvasScenes::of(self.ui.window(), self.ctx.graph_ctx()).expect("the canvas recorded")
    }

    /// The canvas's geometry, for tests that assert on what a record filled into it and what a sweep
    /// released.
    pub(crate) fn geometry(&self) -> &CanvasGeometry {
        self.scene().geometry()
    }

    /// The size of the pane on screen.
    pub(crate) fn pane_size(&self) -> Vec2 {
        let pane = self.ui.rect(canvas::outer_wid(GraphId::Main));
        Vec2::from(pane.expect("the canvas recorded").size)
    }

    /// The cached world rect wires anchor to and the cull reads, or `None` once the node's entry
    /// was evicted. Unlike [`Self::node_rect`] it survives the node being culled.
    pub(crate) fn node_world_rect(&self, node_id: NodeId) -> Option<Rect> {
        let graph_ctx = self.ctx.graph_ctx();
        let node = graph_ctx
            .node(node_id)
            .expect("the document still holds that node");
        self.geometry().node_world_rect(node_id, node.pos)
    }
}

/// Whether a frame applies the graph intents it raises to the document, as the session's drains do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppliesIntents {
    No,
    Yes,
}

/// One canvas frame as the window runs it, and what its update raised.
#[derive(Debug)]
struct CanvasFrame<'a> {
    window: &'a WindowSettings,
    graph_ui: &'a mut GraphUi,
    ctx: &'a mut GraphCtxFixture,
    asks: &'a mut Vec<CanvasAction>,
    applies: AppliesIntents,
    out: Requests,
    recorded_at: Cell<Option<u64>>,
}

impl<'a> CanvasFrame<'a> {
    fn new(
        window: &'a WindowSettings,
        graph_ui: &'a mut GraphUi,
        ctx: &'a mut GraphCtxFixture,
        asks: &'a mut Vec<CanvasAction>,
        applies: AppliesIntents,
    ) -> Self {
        Self {
            window,
            graph_ui,
            ctx,
            asks,
            applies,
            out: Requests::default(),
            recorded_at: Cell::new(None),
        }
    }

    /// What the last frame raised. A frame that ran no record raised nothing a test can read.
    fn finish(self, ui: &Harness) -> Requests {
        assert_eq!(
            self.recorded_at.get(),
            Some(ui.window().render_frame_idx()),
            "the last frame ran no record pass",
        );
        self.out
    }

    /// The pane beside the stage its input runs over.
    fn staged<'f>(
        &'f mut self,
        window: &'f Window,
        commands: &'f mut Commands<UiAction>,
    ) -> (&'f mut GraphUi, Stage<'f, GraphCtx<'f>>) {
        let stage = Stage {
            ctx: self.ctx.graph_ctx_on(window.display()),
            window,
            out: &mut self.out,
            commands,
        };
        (self.graph_ui, stage)
    }

    fn apply(&mut self) {
        if self.applies == AppliesIntents::Yes {
            let facts = self
                .ctx
                .open
                .drain_requests(self.out.document(), &self.ctx.library);
            self.out.owe_after(facts);
        }
    }
}

impl App for CanvasFrame<'_> {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        let (graph_ui, mut stage) = self.staged(window, commands);
        graph_ui.land_framing(&mut stage);
        self.apply();
        for ask in mem::take(self.asks) {
            let (graph_ui, mut stage) = self.staged(window, commands);
            graph_ui.answer(ask, PointerClaim::Free, &mut stage);
            self.apply();
        }
        for action in actions {
            let (graph_ui, mut stage) = self.staged(window, commands);
            let (ctx, stage) = (stage.ctx, &mut stage);
            match action {
                UiAction::PaneCommand { command, at, .. } => {
                    if command.availability(ctx) != Availability::Unavailable
                        && let Some(action) =
                            command.raise(ctx, Some(at), stage.out, stage.commands)
                    {
                        graph_ui.answer(action, PointerClaim::Free, stage);
                    }
                }
                UiAction::App(command) => stage.out.push_app(command),
                UiAction::Document(request) => stage.out.document().push(request),
                UiAction::SetConst { target, value } => {
                    let request = target.set(value, &ctx.document().graphs, ctx.library());
                    stage
                        .out
                        .document()
                        .push(request.expect("a canvas edits inputs alone"));
                }
                UiAction::Library { compound, action } => {
                    graph_ui.answer_library(compound, action, stage);
                }
                UiAction::AddPreview { graph, output, pos } => {
                    let plan = PreviewSpawn::plan(ctx.library(), graph, output, pos);
                    stage
                        .out
                        .push_plan(graph, plan.expect("the row shows with the func"));
                }
                UiAction::Canvas { action, .. } => {
                    graph_ui.answer(action, PointerClaim::Free, stage);
                }
                UiAction::Escape(mods) => {
                    if graph_ui.gestures.in_flight() {
                        graph_ui.gestures.cancel(ctx, stage.out);
                    } else if mods == Modifiers::NONE && !ctx.selected().is_empty() {
                        let clear = GraphIntent::clear_selection();
                        stage.out.push_graph(ctx.graph(), clear);
                    }
                }
                UiAction::Command { .. }
                | UiAction::CloseSheet
                | UiAction::RenameTab(_)
                | UiAction::Interface { .. }
                | UiAction::AddPort { .. }
                | UiAction::Viewer { .. } => panic!("no canvas raises {action:?}"),
            }
            self.apply();
        }
        let (graph_ui, mut stage) = self.staged(window, commands);
        graph_ui.settle(&mut stage);
        self.apply();
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        let recorder = frame.begin(self.window.clone());
        recorder.on_key(Key::Escape, |press| UiAction::Escape(press.mods));
        Panel::vstack()
            .id_salt("pane")
            .size(SizeSpec::FILL)
            .show(recorder, |ui| {
                let ctx = self.ctx.graph_ctx_on(ui.display());
                ui.with_singleton(|ui, scenes: &mut CanvasScenes| {
                    self.graph_ui.record(ui, ctx, scenes.enter(ctx));
                });
            });
        self.recorded_at.set(Some(recorder.render_frame_idx()));
    }
}
