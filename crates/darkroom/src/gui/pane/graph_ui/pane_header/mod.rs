//! The band floating over the top of a compound's pane: at the left the path of names from the main
//! graph down to the pane, with the compound's count of uses and standing, on one bar; at the right
//! its actions on another. The main graph's pane has none, as its tab says all of it.
//!
//! - **Bars floating over the canvas**, in the glass the viewer's wear, so the tab strip sits on the
//!   pane it names. As Blender's Region Overlap draws an editor's toolbar and sidebar over its main
//!   region ([preferences](https://docs.blender.org/manual/en/latest/editors/preferences/interface.html)).
//!   Refused: a band fixed above the canvas, which set the tabs apart from their pane. Cost: the
//!   bars cover the nodes under them; between them a press reaches the canvas.

mod crumbs;
mod library_actions;

use palantir::{Align, ClipMode, Configure, Panel, SizeSpec, Spacing, VAlign, WidgetId};
use scenarium::{CompoundId, GraphId};

use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::pane_header::library_actions::LibraryActions;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::Ui;
use crate::gui::widgets::pill;

/// What the header keeps across frames: what it asks of the library.
#[derive(Debug, Default)]
pub(crate) struct PaneHeader {
    pub(super) library: LibraryActions,
}

impl PaneHeader {
    /// Record the band over the pane of `compound`, `graph_ctx`'s graph.
    pub(super) fn show(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>, compound: CompoundId) {
        let graph = GraphId::Compound(compound);
        let theme = graph_ctx.theme();
        let margin = theme.space.sm;
        // The actions stand alone, so they never give way; the path takes what the band leaves it as
        // of the last layout, where the pane's name gives way first and the bar clips what still
        // runs past it. Refused: both in one row, which shares a shortfall among its children and
        // squeezes the actions too.
        let mut last_w = |wid: WidgetId| ui.tracked_size(wid).map(|size| size.w);
        let path_w_max = last_w(wid::pane_header(graph)).map_or(f32::INFINITY, |band_w| {
            let actions_w = last_w(actions_wid(graph)).unwrap_or(0.0);
            (band_w - 3.0 * margin - actions_w).max(0.0)
        });
        // A band with no sense of its own: between the bars a press reaches the canvas.
        Panel::zstack()
            .id(wid::pane_header(graph))
            .size(SizeSpec::FILL_W)
            .padding(Spacing::new(margin, margin, margin, 0.0))
            .show(ui, |ui| {
                let path = Panel::zstack()
                    .id(path_wid(graph))
                    .align(Align::TOP_LEFT)
                    .max_size((path_w_max, f32::INFINITY))
                    .clip(ClipMode::Rect);
                let row = Panel::hstack().id_salt("row").child_align(VAlign::Center);
                pill::show(ui, theme, path, row, |ui| {
                    // As tall as a chip, so the bar lines up with the actions'.
                    Panel::hstack()
                        .id_salt("path")
                        .min_size((0.0, theme.icon.toolbar.side()))
                        .padding((theme.space.sm, 0.0))
                        .gap(theme.space.sm)
                        .child_align(VAlign::Center)
                        .show(ui, |ui| {
                            crumbs::show(ui, graph_ctx, compound, &self.library);
                        });
                });
                let actions = Panel::zstack()
                    .id(actions_wid(graph))
                    .align(Align::TOP_RIGHT);
                let row = Panel::hstack().id_salt("row").child_align(VAlign::Center);
                pill::show(ui, theme, actions, row, |ui| {
                    self.library.show(ui, graph_ctx, compound);
                });
            });
    }
}

/// The main graph's name, as its tab and a path name it.
pub(crate) const MAIN: &str = "Main";

fn path_wid(graph: GraphId) -> WidgetId {
    wid::pane_header(graph).with("path")
}

fn actions_wid(graph: GraphId) -> WidgetId {
    wid::pane_header(graph).with("actions")
}

#[cfg(test)]
mod tests;
