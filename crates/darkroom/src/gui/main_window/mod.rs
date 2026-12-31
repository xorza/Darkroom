//! The editor's window: the surround around the dock and a pane per open graph.
//!
//! # Decisions
//!
//! - **A graph pane's state is per graph.** Each open graph has its own `GraphUi`, its gestures and
//!   menus, and its own `CanvasScene` in the window. One pointer still makes one drag: a gesture
//!   starts on a canvas while no other holds one.

pub(crate) mod dock_panes;
pub(crate) mod menu_bar;
pub(crate) mod notes;
pub(crate) mod run_controls;
pub(crate) mod sheet;
pub(crate) mod start;
pub(crate) mod top_bar;

use std::collections::{BTreeMap, HashMap};

use palantir::{
    Configure, DockTabs, DockView, Panel, Recording, Scroll, SizeSpec, TabOverflow, WidgetId,
};
use scenarium::{CompoundId, GraphId};

use crate::core::document::Document;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::open_document::OpenDocument;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::library_action::LibraryAction;
use crate::gui::frame::viewer_action::ViewerAction;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::main_window::dock_panes::DockPanes;
use crate::gui::pane::graph_ui::GraphUi;
use crate::gui::pane::graph_ui::canvas_scene::CanvasScenes;
use crate::gui::pane::graph_ui::gesture::gestures::PointerClaim;
use crate::gui::pane::image_viewer::{ImageViewer, ViewerLook};
use crate::gui::pane::inspector;
use crate::gui::stage::Stage;
use crate::gui::ui_action::{Ui, UiAction};

/// Smallest a dock pane can be squeezed on its split axis, in logical px.
const MIN_PANE: f32 = 220.0;

/// Top of darkroom's UI tree: the top bar, the dock under it and the notes over both, plus the
/// per-view state the dock's panes render into. The pane machinery is [`DockView`]'s, and what
/// each tab kind looks like is [`DockPanes`]'s.
///
/// Each entry point takes a [`DocCtx`], which each graph pane narrows to its graph's [`GraphCtx`]:
/// the update's in a [`Stage`], the record's alone.
#[derive(Default, Debug)]
pub(crate) struct MainWindow {
    /// One canvas per graph a tab shows, made when the tab first shows and dropped when its last
    /// tab closes.
    pub(crate) graph_panes: BTreeMap<GraphId, GraphUi>,
    /// One image-viewer navigation state per rendered viewer tab ([`TabRef::Viewer`]), keyed by
    /// what the tab shows; the following viewer's is made anew when its preview changes.
    pub(crate) image_viewers: HashMap<ViewTarget, ImageViewer>,
}

impl MainWindow {
    /// Every pane's id derives from it.
    pub(crate) fn dock_wid() -> WidgetId {
        WidgetId::from_hash("darkroom.dock")
    }

    /// The stack a tab that fills the window is recorded into.
    pub(crate) fn filled_wid() -> WidgetId {
        WidgetId::from_hash("darkroom.filled")
    }

    /// Ready the window for the frame's actions: drop what it keeps for a subject the document no
    /// longer holds, and land each framing that waited for the last record's layout.
    pub(crate) fn open_update(&mut self, stage: &mut Stage<'_, DocCtx<'_>>) {
        self.reconcile(stage.ctx.open());
        for graph in shown_graphs(stage.ctx.document()) {
            if let Some(pane) = self.graph_panes.get_mut(&graph) {
                let ctx = GraphCtx::of(stage.ctx, graph);
                pane.land_framing(&mut stage.with(ctx));
            }
        }
    }

    /// Follow the document the frame's actions left, ahead of the record: each pane on screen has
    /// its state, and the canvas a tab hides drops what was held on it, which would resume under a
    /// pointer that moved on.
    pub(crate) fn settle(&mut self, stage: &mut Stage<'_, DocCtx<'_>>) {
        let ctx = stage.ctx;
        let document = ctx.document();
        for (&graph, pane) in &mut self.graph_panes {
            if !shown_graphs(document).any(|shown| shown == graph) {
                pane.gestures.reset();
            }
        }
        for graph in shown_graphs(document) {
            let graph_ctx = GraphCtx::of(ctx, graph);
            let stage = &mut stage.with(graph_ctx);
            self.pane(stage).settle(stage);
        }
        for tab in document.workspace().shown_tabs() {
            let TabRef::Viewer(target) = tab else {
                continue;
            };
            let Some(program_id) = document.workspace().shown_in(target) else {
                continue;
            };
            let viewer = self
                .image_viewers
                .entry(target)
                .or_insert_with(|| ImageViewer::new(target, program_id));
            // The following viewer starts over, at fit, on the next preview.
            if viewer.program_id() != program_id {
                *viewer = ImageViewer::new(target, program_id);
            }
            viewer.settle(ctx.previews(), stage.out);
        }
    }

    pub(crate) fn record(&self, ui: &mut Ui, ctx: DocCtx<'_>, parts: WindowParts<'_>) {
        let WindowParts {
            preferences,
            status,
            process_memory,
            over_picture,
            checker,
        } = parts;
        ui.with_singleton(|_, scenes: &mut CanvasScenes| scenes.reconcile(ctx.open()));
        let mut panes = DockPanes {
            ctx,
            graph_panes: &self.graph_panes,
            image_viewers: &self.image_viewers,
            recent: &preferences.recent,
            viewer_look: ViewerLook {
                over_picture,
                checker,
                preferences: preferences.viewer,
            },
        };
        Panel::zstack().size(SizeSpec::FILL).show(ui, |ui| {
            if let Some(tab) = ctx.document().workspace().filled() {
                let size = ui.tracked_size(Self::filled_wid());
                Panel::zstack()
                    .id(Self::filled_wid())
                    .size(SizeSpec::FILL)
                    .show(ui, |ui| panes.body(ui, tab, size));
            } else {
                Panel::vstack()
                    .id_salt("panes")
                    .size(SizeSpec::FILL)
                    .show(ui, |ui| {
                        top_bar::show(ui, ctx, &preferences.recent, process_memory);
                        DockView::new(ctx.document().workspace().layout())
                            .id(Self::dock_wid())
                            .min_pane(MIN_PANE)
                            .overflow(TabOverflow::Menu)
                            .show(ui, &mut panes)
                            .on_event(ui, |op| UiAction::navigate(Navigation::Arrange(op)));
                    });
            }
            notes::show(ui, ctx, status);
        });
    }

    /// Take back what is held on each canvas on screen, as one Esc does.
    /// Returns whether there was any.
    pub(crate) fn cancel(&mut self, stage: &mut Stage<'_, DocCtx<'_>>) -> bool {
        let mut took = false;
        for graph in shown_graphs(stage.ctx.document()) {
            if let Some(pane) = self.graph_panes.get_mut(&graph)
                && pane.gestures.in_flight()
            {
                let ctx = GraphCtx::of(stage.ctx, graph);
                pane.gestures.cancel(ctx, &mut stage.out.document);
                took = true;
            }
        }
        took
    }

    /// Have `compound`'s pane answer what its band asked of the library.
    pub(crate) fn answer_library(
        &mut self,
        compound: CompoundId,
        action: LibraryAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        debug_assert_eq!(stage.ctx.graph(), GraphId::Compound(compound));
        self.pane(stage).answer_library(compound, action, stage);
    }

    /// The pane of the stage's graph, opened where the window keeps none of it yet.
    fn pane(&mut self, stage: &mut Stage<'_, GraphCtx<'_>>) -> &mut GraphUi {
        self.graph_panes
            .entry(stage.ctx.graph())
            .or_insert_with(|| GraphUi::open(stage))
    }

    /// Have the pane of the stage's graph answer what a row over its canvas, or a command, asked.
    /// The pane of a tab that has not shown yet keeps what waits for its first record.
    pub(crate) fn answer_canvas(
        &mut self,
        action: CanvasAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        let graph = stage.ctx.graph();
        // One pointer makes one drag, over all the panes.
        let held =
            |(&other, pane): (&GraphId, &GraphUi)| other != graph && pane.gestures.holds_pointer();
        let others = if self.graph_panes.iter().any(held) {
            PointerClaim::Held
        } else {
            PointerClaim::Free
        };
        self.pane(stage).answer(action, others, stage);
    }

    /// Have `target`'s viewer answer what a row over it asked.
    pub(crate) fn answer_viewer(
        &mut self,
        target: ViewTarget,
        action: ViewerAction,
        stage: &Stage<'_, AppCtx<'_>>,
    ) {
        if let Some(viewer) = self.image_viewers.get_mut(&target) {
            viewer.answer(stage.window, action, stage.ctx.previews());
        }
    }

    /// Hand what the pane of the tab `from` keeps to `to`, which the tab turns into: a viewer's
    /// framing, an inspector's scroll.
    pub(crate) fn turn_pane(
        &mut self,
        from: TabRef,
        to: TabRef,
        stage: &mut Stage<'_, AppCtx<'_>>,
    ) {
        match (from, to) {
            (TabRef::Viewer(from), TabRef::Viewer(to)) => {
                if let Some(viewer) = self.image_viewers.remove(&from) {
                    self.image_viewers.insert(to, viewer.turned(to));
                }
            }
            (TabRef::Inspector(from), TabRef::Inspector(to)) => {
                let offset = Scroll::offset(stage.window, inspector::scroll_wid(from));
                Scroll::set_offset(stage.commands, inspector::scroll_wid(to), offset);
            }
            _ => unreachable!("a pin keeps the kind of its tab: {from:?} into {to:?}"),
        }
    }

    /// Drop each canvas whose graph no tab shows, and each viewer whose tab closed: scoped to the
    /// tab, not the node, as a closed tab's node may still be in the graph.
    fn reconcile(&mut self, open: &OpenDocument) {
        let layout = open.document().workspace().layout();
        self.graph_panes
            .retain(|&graph, _| layout.all_tabs().any(|tab| tab.graph() == Some(graph)));
        self.image_viewers
            .retain(|&target, _| layout.all_tabs().any(|tab| tab == TabRef::Viewer(target)));
    }
}

/// The graphs a pane shows now.
fn shown_graphs(document: &Document) -> impl Iterator<Item = GraphId> {
    document.workspace().shown_tabs().filter_map(TabRef::graph)
}
