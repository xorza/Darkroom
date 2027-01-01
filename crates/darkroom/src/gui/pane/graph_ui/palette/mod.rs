//! [`NewNodeUi`]: the right-click / double-click palette that adds a node where the click landed.
//! The roster it lists is [`NodePalette`].

mod landing;
pub(crate) mod node_palette;
pub(crate) mod palette_rows;

use std::iter;

use glam::Vec2;
use palantir::{Configure, EditEnd, Key, Menu, Scroll, Size, UiCommands, WidgetId, Window};
use scenarium::NodeId;

use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::canvas_action::{CanvasAction, PaletteAction};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::read_at::ReadAt;
use crate::gui::pane::graph_ui::aim::Aim;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::palette::landing::DroppedEnd;
use crate::gui::pane::graph_ui::palette::node_palette::NodePalette;
use crate::gui::pane::graph_ui::palette::palette_rows::PaletteRows;
use crate::gui::port_ref::PortRef;
use crate::gui::stage::Stage;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};

pub(crate) const SEARCH_FIELD_WID: WidgetId = WidgetId::named("darkroom.palette.search");
pub(crate) const SEARCH_ROW_WID: WidgetId = WidgetId::named("darkroom.palette.search_row");
pub(crate) const DESCRIPTION_WID: WidgetId = WidgetId::named("darkroom.palette.description");
pub(crate) const RESULTS_WID: WidgetId = WidgetId::named("darkroom.palette.results");

/// What an open palette picks a node for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Purpose {
    #[default]
    Add,
    /// A wire dropped on empty canvas, by the port it grew out of, which the rows land on a port of
    /// their new node.
    Wire(PortRef),
    /// Replace with…: a pick raises the Replace dialog for this node instead of adding one.
    Replace(NodeId),
}

/// What the palette is asked to open for, by a command, a click or a dropped wire.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PaletteAsk {
    pub(crate) purpose: Purpose,
    /// Where in the window; with none, the canvas's center stands for it.
    pub(crate) at: Option<Vec2>,
}

/// Right-click or double-click on empty canvas → popup listing every `Func` the context's library
/// holds plus the built-in specials: under their categories with no query, ranked by match with
/// one, and one category's alone where one is picked at the left. The focused row, which the arrow
/// keys and the moving pointer choose alike, shows its whole description below. A click or Enter on
/// it emits the intent that adds it at the click's world position. Outside-click and Esc dismiss. It is the canvas's menu, so palantir keeps whether it
/// is open, and this what it was opened for.
#[derive(Default, Debug)]
pub(crate) struct NewNodeUi {
    /// Inner-canvas pre-transform position of the last open, so the node lands under the click.
    world_pos: Vec2,
    purpose: Purpose,
    /// The palette's search box, cleared on each open; filters and ranks the entries by name,
    /// category and description, case-insensitively.
    search: Search,
}

/// The palette's search text, its case-folded copy, and the rows it matched, together so the fold
/// reuses one allocation. The rows are filtered again when the fold changes, and when the
/// definitions they were read off do ([`Self::at`]): a row names a port its entry declares.
#[derive(Default, Debug)]
struct Search {
    text: String,
    folded: String,
    /// The category picked at the left; `None` for all, as a new query searches every one.
    category: Option<String>,
    rows: PaletteRows,
    focused: usize,
    at: ReadAt,
}

impl Search {
    /// Folds the text and reports whether the fold changed.
    fn fold(&mut self) -> bool {
        let lowered = || self.text.chars().flat_map(char::to_lowercase);
        if lowered().eq(self.folded.chars()) {
            return false;
        }
        self.folded.clear();
        self.folded.extend(lowered());
        true
    }

    /// List what `palette` has for the query, the first row focused.
    fn list(&mut self, palette: &NodePalette<'_>) {
        palette.filter(self);
        self.focused = 0;
    }

    /// Have the list show the focused row, as the query or a key moved it.
    fn reveal(&self, commands: &mut UiCommands) {
        Scroll::reveal(commands, RESULTS_WID, node_palette::row_wid(self.focused));
    }

    /// List the rows anew: the focus stays on its row, or goes to the first where that row went.
    fn follow(&mut self, palette: &NodePalette<'_>) {
        let focused = self.rows.get(self.focused);
        palette.filter(self);
        self.focused = focused
            .and_then(|listed| self.rows.pos(listed))
            .unwrap_or(0);
    }
}

impl NewNodeUi {
    /// Opens the palette for `purpose` at `aim`.
    pub(crate) fn open(&mut self, purpose: Purpose, aim: Aim, stage: &mut Stage<'_, GraphCtx<'_>>) {
        self.world_pos = aim.world;
        self.purpose = purpose;
        let canvas = canvas::outer_wid(stage.ctx.graph());
        Menu::open_at(stage.commands, canvas, aim.window);
        self.search.text.clear();
        self.search.folded.clear();
        self.search.category = None;
        let palette = self.palette(stage.ctx);
        self.search.list(&palette);
        // One opened again before the last was gone from a record keeps that one's scroll.
        Scroll::set_offset(stage.commands, RESULTS_WID, Vec2::ZERO);
    }

    /// Does what a person did in the open palette.
    pub(crate) fn answer(&mut self, action: PaletteAction, stage: &mut Stage<'_, GraphCtx<'_>>) {
        match action {
            PaletteAction::Search(query) => self.search(query, stage),
            PaletteAction::Key(key) => self.walk(key, stage.commands),
            PaletteAction::Pointer(at) => self.point(at, stage.window),
            PaletteAction::Category(idx) => self.pick_category(idx, stage),
            PaletteAction::End(EditEnd::Submitted) => self.submit(stage),
            PaletteAction::End(_) => {}
            PaletteAction::Pick(idx) => {
                self.pick(idx, stage);
            }
        }
    }

    /// Lists the rows anew where the definitions they were read off moved. A closed palette's too,
    /// as one opened in this very update counts as open only after it.
    pub(crate) fn settle(&mut self, graph_ctx: GraphCtx<'_>) {
        if self.search.at != graph_ctx.read_at() {
            let palette = self.palette(graph_ctx);
            self.search.follow(&palette);
        }
    }

    /// The search field holds `query`.
    fn search(&mut self, query: String, stage: &mut Stage<'_, GraphCtx<'_>>) {
        self.search.text = query;
        if self.search.fold() {
            self.search.category = None;
            let palette = self.palette(stage.ctx);
            self.search.list(&palette);
            self.search.reveal(stage.commands);
        }
    }

    /// List one category alone, by its place among those listed, or all of them for `None`. The
    /// typing goes on in the search field.
    fn pick_category(&mut self, idx: Option<usize>, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let palette = self.palette(stage.ctx);
        self.search.category = idx.and_then(|idx| palette.category(&self.search, idx));
        self.search.list(&palette);
        Scroll::set_offset(stage.commands, RESULTS_WID, Vec2::ZERO);
        stage.commands.focus(SEARCH_FIELD_WID);
    }

    /// Focus the row the pointer moved onto, at `at`. A row that a scroll brought under a pointer at
    /// rest takes no focus from the arrow keys.
    fn point(&mut self, at: Vec2, window: &Window) {
        let holds = |wid| window.rect(wid).is_some_and(|rect| rect.contains(at));
        if holds(RESULTS_WID)
            && let Some(idx) =
                (0..self.search.rows.len()).find(|&idx| holds(node_palette::row_wid(idx)))
        {
            self.search.focused = idx;
        }
    }

    /// Move the focused row by Up or Down.
    fn walk(&mut self, key: Key, commands: &mut UiCommands) {
        let search = &mut self.search;
        let to = match key {
            Key::ArrowDown => (search.focused + 1).min(search.rows.len().saturating_sub(1)),
            Key::ArrowUp => search.focused.saturating_sub(1),
            _ => return,
        };
        if to != search.focused {
            search.focused = to;
            search.reveal(commands);
        }
    }

    /// Pick the focused row, which closes the palette.
    fn submit(&self, stage: &mut Stage<'_, GraphCtx<'_>>) {
        if self.pick(self.search.focused, stage) {
            Menu::close(stage.commands, canvas::outer_wid(stage.ctx.graph()));
        }
    }

    /// Records the palette while open.
    pub(crate) fn record(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>) {
        let size = popup_size(graph_ctx.theme(), ui.display().logical_rect().size);
        let graph = graph_ctx.graph();
        let in_palette = move |action| UiAction::Canvas {
            graph,
            action: CanvasAction::Palette(action),
        };
        Menu::for_id(canvas::outer_wid(graph))
            .size((size.w, size.h))
            .show(ui, |ui| {
                ui.map(in_palette, |ui| {
                    self.palette(graph_ctx).body(ui, &self.search);
                });
            });
    }

    fn palette<'a>(&self, graph_ctx: GraphCtx<'a>) -> NodePalette<'a> {
        let (replacing, dropped) = match self.purpose {
            Purpose::Add => (false, None),
            Purpose::Wire(source) => (false, DroppedEnd::of(graph_ctx, source)),
            Purpose::Replace(_) => (true, None),
        };
        NodePalette {
            graph_ctx,
            // Rows are picked at the position the open captured, not where the pointer has drifted.
            pos: self.world_pos,
            replacing,
            dropped,
        }
    }

    /// Raises what a pick of the row listed at `idx` means: the `AddNode` with the wire whose drop
    /// opened the palette laid onto the port the row names, or the Replace dialog. `false` where the
    /// row's entry is gone.
    fn pick(&self, idx: usize, stage: &mut Stage<'_, GraphCtx<'_>>) -> bool {
        let palette = self.palette(stage.ctx);
        let Some(picked) = self.search.rows.get(idx).and_then(|row| palette.pick(row)) else {
            return false;
        };
        let graph = stage.ctx.graph();
        if let Purpose::Replace(node_id) = self.purpose {
            let GraphIntent::AddNode { node, .. } = picked.add else {
                unreachable!("a palette pick adds a node");
            };
            debug_assert!(
                picked.brought.compounds.is_empty(),
                "a replace lists no library entry"
            );
            stage.out.push_app(AppCommand::ProposeReplace {
                graph,
                node_id,
                with: Box::new(node),
            });
            return true;
        }
        let mut plan = Plan::default();
        plan.bring(picked.brought);
        plan.graph(graph, iter::once(picked.add).chain(picked.wire));
        stage.out.document.push_plan(graph, plan);
        true
    }
}

/// The palette's size: [`POPUP_SIZE`], held inside a window of `surface` with the theme's
/// `space.lg` of it left over, and never below [`POPUP_SIZE_MIN`]. The same whatever it lists, so
/// nothing in it moves as a query narrows the rows.
fn popup_size(theme: &Theme, surface: Size) -> Size {
    let side = |full: f32, surface: f32, min: f32| full.min(surface - theme.space.lg).max(min);
    Size::new(
        side(POPUP_SIZE.w, surface.w, POPUP_SIZE_MIN.w),
        side(POPUP_SIZE.h, surface.h, POPUP_SIZE_MIN.h),
    )
}

/// The palette's size when the window has room: past it, the results scroll.
const POPUP_SIZE: Size = Size::new(560.0, 490.0);

/// Floor under the palette's size: a window too small for the theme's cap still gets a search field
/// and a few rows.
const POPUP_SIZE_MIN: Size = Size::new(320.0, 200.0);

#[cfg(test)]
mod tests;
