//! The editor's window: the surround around the dock and a pane per open graph.
//!
//! # Decisions
//!
//! - **A graph pane's state is per graph.** Each open graph has its own `GraphUi`: its geometry,
//!   its gestures and the revision its caches were swept at. One pointer still makes one drag, as a
//!   gesture latches on its own canvas.

pub(crate) mod dock_panes;
pub(crate) mod menu_bar;
pub(crate) mod status_bar;

use crate::gui::frame::canvas_action::CanvasAction;
use std::collections::{BTreeMap, HashMap};

use crate::gui::ui_action::Ui;
use palantir::{
    Chrome, Configure, DockOperation, DockView, Panel, Size, SizeSpec, TabOverflow, VAlign,
    WidgetId,
};
use scenarium::{CompoundId, GraphId};

use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::viewport::Viewport;
use crate::core::open_document::OpenDocument;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::library_action::LibraryAction;
use crate::gui::frame::pane_ask::PaneAsk;
use crate::gui::frame::stage::Stage;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::dock_panes::DockPanes;
use crate::gui::pane::graph_ui::GraphUi;
use crate::gui::pane::graph_ui::gesture::gestures::Gestures;
use crate::gui::pane::image_viewer::ImageViewer;

/// Smallest a dock pane can be squeezed on its split axis, in logical px.
const MIN_PANE: f32 = 220.0;

/// Top of darkroom's UI tree: the surround (menu bar, status bar) around the dock, plus the
/// per-view state the dock's panes render into. The pane machinery is [`DockView`]'s, and what
/// each tab kind looks like is [`DockPanes`]'s.
///
/// Each entry point takes a [`DocCtx`], settled by the time the caller reaches it, in a
/// [`Stage`]; each graph pane narrows it to its graph's [`GraphCtx`].
#[derive(Default, Debug)]
pub(crate) struct MainWindow {
    /// One canvas per graph a tab shows, made when the tab first shows and dropped when its last
    /// tab closes.
    pub(crate) graph_panes: BTreeMap<GraphId, GraphUi>,
    /// One image-viewer navigation state per rendered viewer tab ([`TabRef::Viewer`]), keyed by
    /// what the tab shows; the following viewer's is made anew when its preview changes.
    pub(crate) image_viewers: HashMap<ViewTarget, ImageViewer>,
    /// The window's logical size at the last record pass; see [`Self::record`].
    recorded_size: Option<Size>,
    /// Kept so the navigation scan and the record reuse one buffer.
    dock_ops: Vec<DockOperation<TabRef>>,
    /// The compound whose tab the next record opens the name of.
    renaming: Option<CompoundId>,
}

impl MainWindow {
    /// Shared by the dock's scan and record; every pane's id derives from it.
    pub(crate) fn dock_wid() -> WidgetId {
        WidgetId::from_hash("darkroom.dock")
    }

    /// Navigation scan: surface tab activate/close/drag-drop from *last* frame's chip responses.
    /// Runs at the top of the frame so a switch applies before the record: no first-frame gap.
    ///
    /// The panes' own input reads are the input stage's, over the arrangement this phase's drain
    /// settles. The ops are handed to the frame's queue, where dock ops travel beside graph
    /// edits, stay out of undo, and are validated before a save.
    pub(crate) fn scan_navigation(&mut self, ui: &mut Ui, stage: &mut Stage<'_, DocCtx<'_>>) {
        let ops = &mut self.dock_ops;
        ops.clear();
        let layout = &stage.ctx.document().layout;
        DockView::scan(ui, Self::dock_wid(), layout, ops);
        for op in ops.drain(..) {
            stage.out.push_view(op);
        }
    }

    /// Input stage: input-derived graph mutations for the already-settled active graph, after
    /// the per-pane visibility reconcile.
    ///
    /// A pane that became visible this frame owes a relayout, as a canvas that has never recorded
    /// has no cached geometry to draw its first frame from.
    pub(crate) fn input(&mut self, ui: &mut Ui, stage: &mut Stage<'_, DocCtx<'_>>) {
        let display = ui.display();
        let layout = &stage.ctx.document().layout;
        let shown = || layout.active_tabs().filter_map(TabRef::graph);
        // Once for the window, ahead of the panes, so that one Esc acts once.
        let escape = Gestures::escape_scope(
            shown()
                .filter_map(|graph| self.graph_panes.get(&graph))
                .map(|pane| &pane.gestures),
        );
        // Reached from `active_tabs`, so a pane is showing the graph by construction. No other
        // kind derives a document mutation from input: preferences edits go through their own
        // widgets, and a viewer only navigates its own texture.
        for graph in shown() {
            // Inside the loop, so a gesture one pane latches this frame counts for the next.
            let others = Gestures::pointer_claim(
                shown()
                    .filter(|&other| other != graph)
                    .filter_map(|other| self.graph_panes.get(&other))
                    .map(|pane| &pane.gestures),
            );
            let ctx = GraphCtx::of(stage.ctx, graph, display);
            self.graph_panes.entry(graph).or_default().input(
                ui,
                escape,
                others,
                &mut stage.with(ctx),
            );
        }
    }

    /// Ready the panes on screen for a record pass that no input stage ran just before; see
    /// [`GraphUi::settle`].
    pub(crate) fn settle(&mut self, ui: &Ui, stage: &mut Stage<'_, DocCtx<'_>>) {
        let display = ui.display();
        // No other kind keeps anything a second pass reads from the rects of the first.
        for graph in stage
            .ctx
            .document()
            .layout
            .active_tabs()
            .filter_map(TabRef::graph)
        {
            let ctx = GraphCtx::of(stage.ctx, graph, display);
            self.graph_panes
                .entry(graph)
                .or_default()
                .settle(ui, &mut stage.with(ctx));
        }
    }

    pub(crate) fn record(
        &mut self,
        ui: &mut Ui,
        stage: &mut Stage<'_, DocCtx<'_>>,
        parts: WindowParts<'_>,
    ) {
        let WindowParts {
            preferences,
            status,
            checker,
        } = parts;
        let ctx = stage.ctx;
        // A pane reads its size off the last arranged pass, so a pass at a new window size draws
        // for the old one: record again. A live resize pays two passes a frame. The size alone, not
        // the whole `Display`, whose refresh rate moves nothing. Refused: culling by the window's
        // surface, which leaves the canvas's dots, its header and an image viewer's fit stale.
        let size = ui.display().logical_size();
        if self
            .recorded_size
            .replace(size)
            .is_some_and(|last| last != size)
        {
            stage.out.owe_relayout();
        }
        let fill = ctx.theme().colors.surround_bg;
        let Self {
            graph_panes,
            image_viewers,
            recorded_size: _,
            dock_ops,
            renaming,
        } = self;
        Panel::vstack().size(SizeSpec::FILL).show(ui, |ui| {
            Panel::hstack()
                .id_salt("surround_row")
                .size(SizeSpec::FILL_W)
                .child_align(VAlign::Bottom)
                .chrome(Chrome::new(fill))
                .show(ui, |ui| {
                    menu_bar::show(ui, ctx, &preferences.recent);
                });
            let mut panes = DockPanes {
                stage: stage.with(ctx),
                graph_panes,
                image_viewers,
                preferences,
                checker,
                renaming: renaming.take(),
            };
            dock_ops.clear();
            DockView::emitting(Self::dock_wid(), &ctx.document().layout, dock_ops)
                .min_pane(MIN_PANE)
                .overflow(TabOverflow::Menu)
                .show(ui, &mut panes);
            // Ratio drags and split-menu picks.
            for op in dock_ops.drain(..) {
                stage.out.push_view(op);
            }
            status_bar::show(ui, ctx, status);
        });
    }

    /// Have `compound`'s pane answer what its band asked of the library.
    pub(crate) fn answer_library(
        &mut self,
        compound: CompoundId,
        action: LibraryAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        self.graph_panes
            .entry(GraphId::Compound(compound))
            .or_default()
            .answer_library(compound, action, stage);
    }

    /// Have `graph`'s pane answer what a row over its canvas asked.
    pub(crate) fn answer_canvas(
        &mut self,
        graph: GraphId,
        action: CanvasAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        if let Some(pane) = self.graph_panes.get_mut(&graph) {
            pane.answer(action, stage);
        }
    }

    /// Edit `compound`'s name in the chip of its tab, as the next record shows it.
    pub(crate) const fn rename_tab(&mut self, compound: CompoundId) {
        self.renaming = Some(compound);
    }

    /// Frame the image of `target`'s viewer by `view`, or by the fit for `None`.
    pub(crate) fn frame_image(&mut self, target: ViewTarget, view: Option<Viewport>) {
        if let Some(viewer) = self.image_viewers.get_mut(&target) {
            viewer.frame(view);
        }
    }

    /// Hand `ask` to `graph`'s pane, which answers it at its next input stage.
    pub(crate) fn ask(&mut self, graph: GraphId, ask: PaneAsk) {
        self.graph_panes.entry(graph).or_default().ask(ask);
    }

    /// Release everything this window caches for a subject the document no longer holds: a
    /// canvas whose graph no tab shows, each canvas's `NodeId`-keyed tables (see
    /// [`GraphUi::sweep`]), swept only when its graph's revision moved, and the per-tab viewer
    /// state. Driven from `App::sweep` once a frame; a new cache joins it.
    pub(crate) fn reconcile(&mut self, open: &OpenDocument) {
        let document = open.document();
        self.graph_panes.retain(|&graph, _| {
            document
                .layout
                .all_tabs()
                .any(|tab| tab.graph() == Some(graph))
        });
        for (&graph, pane) in &mut self.graph_panes {
            pane.sweep(document.graphs.graph(graph), open.graph_revision(graph));
        }
        // Scoped to the tab, not the node: a closed tab's node may still be in the graph.
        self.image_viewers.retain(|&target, _| {
            document
                .layout
                .all_tabs()
                .any(|tab| tab == TabRef::Viewer(target))
        });
    }
}

#[cfg(test)]
mod tests {
    use std::mem;

    use scenarium::{GraphId, NodeId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::gui::main_window::MainWindow;
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;

    /// A canvas's node caches are swept only when its graph's revision moved: a node removed
    /// behind the edit pipeline's back stays cached, and a removal through it sweeps every node
    /// gone by then. A canvas whose graph no tab shows goes.
    #[test]
    fn the_node_caches_are_swept_only_after_the_revision_moves() {
        use crate::core::edit::document_request::DocumentRequest;
        use crate::core::open_document::EditSource;

        let fixture = DocumentFixture::probes(2);
        let (stays, leaves) = (fixture.node(0), fixture.node(1));
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let mut window = MainWindow::default();
        window
            .graph_panes
            .insert(GraphId::Main, mem::take(&mut h.graph_ui));
        let cached = |window: &MainWindow, id: NodeId| {
            window.graph_panes[&GraphId::Main]
                .geometry()
                .caches_node(id)
        };
        window.reconcile(&h.ctx.open);
        assert!(cached(&window, stays) && cached(&window, leaves));

        h.ctx.open.document_mut().remove_node(GraphId::Main, leaves);
        window.reconcile(&h.ctx.open);
        assert!(cached(&window, leaves), "no revision move, no sweep");

        let _facts = h.ctx.open.commit(
            [DocumentRequest::edit(
                GraphId::Main,
                GraphIntent::RemoveNode { node_id: stays },
            )],
            &h.ctx.library,
            EditSource::App,
        );
        window.reconcile(&h.ctx.open);
        assert!(!cached(&window, stays) && !cached(&window, leaves));
    }
}
