//! [`NewNodeUi`]: the right-click / double-click palette that adds a node where the click landed.
//! The roster it lists is [`NodePalette`].

mod landing;
pub(crate) mod node_palette;
pub(crate) mod palette_rows;

use std::iter;
use std::mem;

use crate::gui::ui_action::Ui;
use glam::Vec2;
use palantir::WidgetId;
use scenarium::NodeId;

use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::read_at::ReadAt;
use crate::gui::pane::graph_ui::canvas::Aim;
use crate::gui::pane::graph_ui::gesture::anchored_menu::{AnchoredMenu, PopupShape};
use crate::gui::pane::graph_ui::gesture::new_node_ui::landing::DroppedEnd;
use crate::gui::pane::graph_ui::gesture::new_node_ui::node_palette::{NodePalette, Opening};
use crate::gui::pane::graph_ui::gesture::new_node_ui::palette_rows::PaletteRows;
use crate::gui::port_ref::PortRef;
use crate::gui::theme::Theme;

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

/// Right-click or double-click on empty canvas → popup listing every `Func` the context's library
/// holds plus the built-in specials: under their categories with no query, ranked by match with
/// one. A click or Enter on the focused row emits the intent that adds it at the click's world
/// position. Outside-click and Esc dismiss.
#[derive(Default, Debug)]
pub(crate) struct NewNodeUi {
    menu: AnchoredMenu,
    /// Inner-canvas pre-transform position of the current open, so the node lands under the click.
    world_pos: Vec2,
    purpose: Purpose,
    /// The palette's search box, cleared on each open; filters and ranks the entries by name,
    /// category and description, case-insensitively.
    search: Search,
    opening: Opening,
}

/// The palette's search text, its case-folded copy, and the rows it matched, together so the fold
/// reuses one allocation. The rows are filtered again when the fold changes, and when the
/// definitions they were read off do ([`Self::at`]): a row names a port its entry declares.
#[derive(Default, Debug)]
struct Search {
    text: String,
    folded: String,
    rows: PaletteRows,
    focused: usize,
    at: ReadAt,
}

impl Search {
    /// Folds this frame's text and reports whether the fold changed. Compared before it is
    /// rebuilt, so an unchanged query costs no write.
    fn fold(&mut self) -> bool {
        let lowered = || self.text.chars().flat_map(char::to_lowercase);
        if lowered().eq(self.folded.chars()) {
            return false;
        }
        self.folded.clear();
        self.folded.extend(lowered());
        true
    }
}

impl NewNodeUi {
    /// Closes the palette and drops what it was open for, keeping the buffers' allocation.
    pub(crate) fn reset(&mut self) {
        self.menu.reset();
        self.purpose = Purpose::Add;
        self.search.text.clear();
        self.search.folded.clear();
        self.opening = Opening::Standing;
    }

    pub(crate) const fn in_flight(&self) -> bool {
        self.menu.is_open()
    }

    /// Opens the palette for `purpose` at the pane's [`Aim`].
    pub(crate) fn open(&mut self, ui: &Ui, graph_ctx: GraphCtx<'_>, purpose: Purpose) {
        let Some(aim) = Aim::of(ui, graph_ctx) else {
            return;
        };
        self.world_pos = aim.world;
        self.purpose = purpose;
        self.menu.open_at(aim.window);
        // Fresh open: empty the filter, filter afresh and focus the search field.
        self.search.text.clear();
        self.opening = Opening::Fresh;
    }

    /// Records the palette while open, and raises what a pick means: the `AddNode` with the wire
    /// whose drop opened it laid onto the port its row names, or the Replace dialog.
    pub(crate) fn record(&mut self, ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let graph_ctx = stage.ctx;
        if !self.menu.is_open() {
            return;
        }
        let opening = mem::take(&mut self.opening);

        // The results scroll in what the cap leaves under the search row.
        let surface = ui.display().logical_rect();
        let max_height = popup_cap(graph_ctx.theme(), surface.size.h);
        let search = &mut self.search;
        // Rows are picked at the position the open captured, not where the pointer has drifted.
        let pos = self.world_pos;
        let shape = PopupShape {
            id_salt: "new_node_popup",
            max_height: Some(max_height),
        };
        let (replacing, dropped) = match self.purpose {
            Purpose::Add => (false, None),
            Purpose::Wire(source) => (false, DroppedEnd::of(graph_ctx, source)),
            Purpose::Replace(_) => (true, None),
        };
        let chosen = self.menu.show(ui, shape, |ui| {
            let palette = NodePalette {
                graph_ctx,
                pos,
                opening,
                replacing,
                dropped,
            };
            palette.body(ui, search)
        });

        let Some(picked) = chosen else {
            return;
        };
        if let Purpose::Replace(node_id) = self.purpose {
            let GraphIntent::AddNode { node, .. } = picked.add else {
                unreachable!("a palette pick adds a node");
            };
            debug_assert!(
                picked.brought.compounds.is_empty(),
                "a replace lists no library entry"
            );
            stage.out.push_app(AppCommand::ProposeReplace {
                graph: stage.ctx.graph(),
                node_id,
                with: Box::new(node),
            });
            return;
        }
        let graph = stage.ctx.graph();
        let mut plan = Plan::default();
        plan.bring(picked.brought);
        plan.graph(graph, iter::once(picked.add).chain(picked.wire));
        stage.out.push_plan(graph, plan);
    }
}

/// The palette's height cap: [`POPUP_MAX_HEIGHT`], held inside a window `surface_h` tall with the
/// theme's `space.lg` of it left over, and never below [`POPUP_MIN_HEIGHT`].
fn popup_cap(theme: &Theme, surface_h: f32) -> f32 {
    POPUP_MAX_HEIGHT
        .min(surface_h - theme.space.lg)
        .max(POPUP_MIN_HEIGHT)
}

/// The palette's height when the window has room: past it, the results scroll.
const POPUP_MAX_HEIGHT: f32 = 400.0;

/// Floor under the palette's height: a window too short for the theme's cap still gets a search
/// field and a few rows.
const POPUP_MIN_HEIGHT: f32 = 120.0;

pub(crate) fn search_field_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.palette.search")
}

pub(crate) fn search_row_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.palette.search_row")
}

pub(crate) fn results_wid() -> WidgetId {
    WidgetId::from_hash("darkroom.palette.results")
}

#[cfg(test)]
mod tests;
