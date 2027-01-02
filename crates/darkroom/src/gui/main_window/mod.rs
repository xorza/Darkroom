//! The editor's window: the surround around the dock and a pane per open graph.
//!
//! # Decisions
//!
//! - **A graph pane's state is per graph, and the pointer's is the window's.** Each open graph has
//!   its own `GraphUi`, with its menus, and its own `CanvasScene` in the window. One pointer makes
//!   one drag, so one value holds it ([`Gestures`]) and names the graph it is on.

pub(crate) mod dock_panes;
pub(crate) mod menu_bar;
pub(crate) mod notes;
pub(crate) mod run_controls;
pub(crate) mod start;
pub(crate) mod top_bar;

use std::collections::BTreeMap;

use palantir::{
    Configure, DockTabs, DockView, Panel, Recording, Scroll, Sizing, TabGroup, TabOverflow,
    WidgetId, Window,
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
use crate::gui::pane::graph_ui::gesture::gestures::Gestures;
use crate::gui::pane::image_viewer::{ImageViewer, ViewerLook};
use crate::gui::pane::inspector;
use crate::gui::stage::Stage;
use crate::gui::ui_action::{Ui, UiAction};
use glam::Vec2;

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
    pub(crate) gestures: Gestures,
    /// One canvas per graph a tab shows, made when the tab first shows and dropped when its last
    /// tab closes.
    pub(crate) graph_panes: BTreeMap<GraphId, GraphUi>,
    /// One image-viewer navigation state per rendered viewer tab ([`TabRef::Viewer`]), keyed by
    /// what the tab shows; the following viewer's is made anew when its preview changes.
    pub(crate) image_viewers: BTreeMap<ViewTarget, ImageViewer>,
}

impl MainWindow {
    /// Every pane's id derives from it.
    pub(crate) const DOCK_WID: WidgetId = WidgetId::named("darkroom.dock");

    /// The stack a tab that fills the window is recorded into.
    pub(crate) const FILLED_WID: WidgetId = WidgetId::named("darkroom.filled");

    /// The tab to give the window to: the one on screen under `at` where that gains by it, else
    /// [`Workspace::fillable`](crate::core::document::workspace::Workspace::fillable). `None` while
    /// one fills, which gives the window back.
    pub(crate) fn fill_target(
        window: &Window,
        document: &Document,
        at: Option<Vec2>,
    ) -> Option<TabRef> {
        let workspace = document.workspace();
        if workspace.filled().is_some() {
            return None;
        }
        let under = at.and_then(|at| {
            let shows_at = |group: &TabGroup<TabRef>| {
                let pane = DockView::pane_id(Self::DOCK_WID, group.id());
                window.rect(pane).is_some_and(|pane| pane.contains(at))
            };
            let group = workspace.layout().groups().find(|group| shows_at(group));
            group.map(TabGroup::active_tab)
        });
        under
            .filter(|tab| tab.fills())
            .or_else(|| workspace.fillable())
    }

    /// Ready the window for the frame's actions: drop what it keeps for a subject the document no
    /// longer holds, and land each framing that waited for the last record's layout.
    pub(crate) fn open_update(&mut self, stage: &mut Stage<'_, DocCtx<'_>>) {
        self.reconcile(stage.ctx.open);
        for graph in shown_graphs(stage.ctx.document()) {
            if let Some(pane) = self.graph_panes.get_mut(&graph) {
                let ctx = GraphCtx::of(stage.ctx, graph);
                pane.land_framing(&mut stage.with(ctx));
            }
        }
    }

    /// Follow the document the frame's actions left, ahead of the record: each pane on screen has
    /// its state, and a canvas or a viewer a tab hides drops what was held on it, which would
    /// resume under a pointer that moved on.
    pub(crate) fn settle(&mut self, stage: &mut Stage<'_, DocCtx<'_>>) {
        let ctx = stage.ctx;
        let document = ctx.document();
        self.gestures
            .settle(stage.window, ctx, &mut stage.out.document);
        for graph in shown_graphs(document) {
            let graph_ctx = GraphCtx::of(ctx, graph);
            open_pane(&mut self.graph_panes, &mut stage.with(graph_ctx)).settle(graph_ctx);
        }
        for (&target, viewer) in &mut self.image_viewers {
            let (workspace, tab) = (document.workspace(), TabRef::Viewer(target));
            let shows = workspace.shown_tabs().any(|shown| shown == tab);
            if !shows || workspace.shown_in(target).is_none() {
                viewer.let_go();
            }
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
            viewer.settle(ctx.app.previews);
        }
    }

    pub(crate) fn record(&self, ui: &mut Ui, ctx: DocCtx<'_>, parts: WindowParts<'_>) {
        let WindowParts {
            status,
            process_memory,
            over_picture,
            checker,
        } = parts;
        ui.with_singleton(|_, scenes: &mut CanvasScenes| scenes.reconcile(ctx.open));
        let mut panes = DockPanes {
            ctx,
            gestures: &self.gestures,
            graph_panes: &self.graph_panes,
            image_viewers: &self.image_viewers,
            viewer_look: ViewerLook {
                over_picture,
                checker,
            },
        };
        Panel::zstack().size(Sizing::FILL).show(ui, |ui| {
            if let Some(tab) = ctx.document().workspace().filled() {
                let size = ui.tracked_size(Self::FILLED_WID);
                Panel::zstack()
                    .id(Self::FILLED_WID)
                    .size(Sizing::FILL)
                    .show(ui, |ui| panes.body(ui, tab, size));
            } else {
                Panel::vstack().size(Sizing::FILL).show(ui, |ui| {
                    top_bar::show(ui, ctx, process_memory);
                    DockView::new(ctx.document().workspace().layout())
                        .id(Self::DOCK_WID)
                        .min_pane(MIN_PANE)
                        .overflow(TabOverflow::Menu)
                        .show(ui, &mut panes)
                        .on_event(ui, |op| UiAction::navigate(Navigation::Arrange(op)));
                });
            }
            notes::show(ui, ctx, status);
        });
    }

    /// Take back what is held on the canvases and the viewers, as one Esc does. Returns whether
    /// there was any.
    pub(crate) fn cancel(&mut self, stage: &mut Stage<'_, DocCtx<'_>>) -> bool {
        let mut took = self.gestures.cancel(stage.ctx, &mut stage.out.document);
        for viewer in self.image_viewers.values_mut() {
            took |= viewer.take_back();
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
        open_pane(&mut self.graph_panes, stage).answer_library(compound, action, stage);
    }

    /// Have the pane of the stage's graph answer what a row over its canvas, or a command, asked.
    /// The pane of a tab that has not shown yet keeps what waits for its first record.
    pub(crate) fn answer_canvas(
        &mut self,
        action: CanvasAction,
        stage: &mut Stage<'_, GraphCtx<'_>>,
    ) {
        open_pane(&mut self.graph_panes, stage).answer(action, &mut self.gestures, stage);
    }

    /// Have `target`'s viewer answer what a row over it asked.
    pub(crate) fn answer_viewer(
        &mut self,
        target: ViewTarget,
        action: ViewerAction,
        stage: &Stage<'_, AppCtx<'_>>,
    ) {
        if let Some(viewer) = self.image_viewers.get_mut(&target) {
            viewer.answer(stage.window, action, stage.ctx.previews);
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
            (TabRef::Graph(_) | TabRef::Viewer(_) | TabRef::Inspector(_), _) => {
                unreachable!("a pin keeps the kind of its tab: {from:?} into {to:?}")
            }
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

/// The pane of the stage's graph, opened where the window keeps none of it yet.
fn open_pane<'a>(
    panes: &'a mut BTreeMap<GraphId, GraphUi>,
    stage: &mut Stage<'_, GraphCtx<'_>>,
) -> &'a mut GraphUi {
    panes
        .entry(stage.ctx.graph())
        .or_insert_with(|| GraphUi::open(stage))
}

/// The graphs a pane shows now.
fn shown_graphs(document: &Document) -> impl Iterator<Item = GraphId> {
    document.workspace().shown_tabs().filter_map(TabRef::graph)
}
