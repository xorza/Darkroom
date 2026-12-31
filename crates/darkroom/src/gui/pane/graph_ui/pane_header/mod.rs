//! The band floating over the top of every graph pane: the run's controls and the path of names
//! from the main graph down to the pane (with a compound's count of uses and standing) on one pill;
//! at the right a compound's actions on a pill, and the zoom, which opens the camera's commands, on
//! a pill of its own.
//!
//! - **Bars floating over the canvas**, in the glass the viewer's wear, so the tab strip sits
//!   on the pane it names. As Blender's Region Overlap draws an editor's toolbar and
//!   sidebar over its main region
//!   ([preferences](https://docs.blender.org/manual/en/latest/editors/preferences/interface.html)).
//!   Refused: a band fixed above the canvas, which set the tabs apart from their pane. Cost: the
//!   pills cover the nodes under them; between them a press reaches the canvas.

mod crumbs;
mod library_actions;

use palantir::{
    Align, Click, ClipMode, Configure, FontWeight, Menu, Panel, SizeSpec, Spacing, Text, TextStyle,
    VAlign, WidgetId,
};
use scenarium::{GraphId, RunKind};

use crate::core::io::preferences::run_mode::RunMode;
use crate::gui::command::Command;
use crate::gui::command_menu::{self, RUN_MENU, Unavailable};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::pane_header::library_actions::LibraryActions;
use crate::gui::pane::graph_ui::{wid, zoom_bar};
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::{pill, support};

/// What the header keeps across frames: what it asks of the library.
#[derive(Debug, Default)]
pub(crate) struct PaneHeader {
    pub(super) library: LibraryActions,
}

impl PaneHeader {
    pub(super) fn show(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>) {
        let graph = graph_ctx.graph();
        let theme = graph_ctx.theme();
        let margin = theme.space.sm;
        // The right side stands alone, so it never gives way; the controls' pill
        // takes what the band leaves it as of the last layout, where the pane's name gives way
        // first and the pill clips what still runs past it. Refused: both in one row, which
        // shares a shortfall among its children and squeezes the zoom too.
        let mut last_w = |wid: WidgetId| ui.tracked_size(wid).map(|size| size.w);
        let controls_w_max = last_w(wid::pane_header(graph)).map_or(f32::INFINITY, |band_w| {
            let right_w = last_w(right_wid(graph)).unwrap_or(0.0);
            (band_w - 3.0 * margin - right_w).max(0.0)
        });
        // A band with no sense of its own: between the pills a press reaches the canvas.
        Panel::zstack()
            .id(wid::pane_header(graph))
            .size(SizeSpec::FILL_W)
            .padding(Spacing::new(margin, margin, margin, 0.0))
            .show(ui, |ui| {
                let controls = Panel::zstack()
                    .id(wid::pane_header(graph).with("controls"))
                    .align(Align::TOP_LEFT)
                    .max_size((controls_w_max, f32::INFINITY))
                    .clip(ClipMode::Rect);
                let row = Panel::hstack().id_salt("row").child_align(VAlign::Center);
                pill::show(ui, theme, controls, row, |ui| {
                    run_controls(ui, graph_ctx);
                    Panel::hstack()
                        .id(wid::pane_header(graph).with("path"))
                        .padding((theme.space.xs, 0.0))
                        .gap(theme.space.sm)
                        .child_align(VAlign::Center)
                        .show(ui, |ui| match graph {
                            GraphId::Main => {
                                let bold = TextStyle {
                                    weight: FontWeight::BOLD,
                                    ..support::body_text(ui, theme)
                                };
                                Text::new(MAIN).style(&bold).show(ui);
                            }
                            GraphId::Compound(compound) => {
                                crumbs::show(ui, graph_ctx, compound, &self.library);
                            }
                        });
                });
                Panel::hstack()
                    .id(right_wid(graph))
                    .align(Align::TOP_RIGHT)
                    .gap(margin)
                    .show(ui, |ui| {
                        if let GraphId::Compound(compound) = graph {
                            let actions =
                                Panel::zstack().id(wid::pane_header(graph).with("actions"));
                            let row = Panel::hstack().id_salt("row").child_align(VAlign::Center);
                            pill::show(ui, theme, actions, row, |ui| {
                                self.library.show(ui, graph_ctx, compound);
                            });
                        }
                        let zoom = Panel::zstack().id(zoom_pill_wid(graph));
                        let row = Panel::hstack().id_salt("row");
                        pill::show(ui, theme, zoom, row, |ui| {
                            zoom_bar::zoom_control(ui, graph_ctx);
                        });
                    });
            });
    }
}

pub(crate) const MAIN: &str = "Main";

/// The run chip, the event loop's and Run on Change's.
///
/// **The run chip is Cancel Run, and lit, only for a run a person asked for.** While a refresh or
/// an event runs it is Run, unlit, and a press takes the refresh back and runs; Cancel Run stays in
/// the menu, and the running node shows its own timer. ComfyUI's Run stays pressable too, and turns
/// to Stop only in its continuous mode
/// ([ComfyQueueButton.vue](https://github.com/Comfy-Org/ComfyUI_frontend/blob/main/src/platform/queue/components/run/ComfyQueueButton.vue)).
/// Refused: Run but lit, as a lit chip means "press to cancel"; Cancel Run for any run, by which
/// the chip and its chord differ. Cost: the chip does not show a long refresh.
fn run_controls(ui: &mut Ui, graph_ctx: GraphCtx<'_>) {
    let (graph, theme) = (graph_ctx.graph(), graph_ctx.theme());
    let activity = graph_ctx.run_state().activity();
    let asked = activity.run == Some(RunKind::Asked);
    let run = if asked {
        Command::CancelRun
    } else {
        Command::Run
    };
    // Run alone idles with a status-colored glyph; the event loop's sits muted beside it.
    let raise = move |command, click: Click| UiAction::PaneCommand {
        graph,
        command,
        at: click.at,
    };
    Chip::command(run_chip_wid(graph), run)
        .selected(asked)
        .idle_glyph(theme.status.success)
        .ink(theme.status.busy)
        .show_icon(ui, theme, Icon::Run)
        .on_click(ui, move |click| raise(run, click));
    Menu::context(&ui.response_for(run_chip_wid(graph))).show(ui, |ui| {
        command_menu::record(ui, RUN_MENU, graph_ctx, Unavailable::Greyed, raise);
    });
    Chip::command(events_chip_wid(graph), Command::ToggleEvents)
        .selected(activity.event_loop)
        .ink(theme.status.busy)
        .show_icon(ui, theme, Icon::RunEvents)
        .on_click(ui, move |click| raise(Command::ToggleEvents, click));
    // A preference, not a run in flight: the accent's on state, as a toggle's.
    Chip::command(
        wid::pane_header(graph).with("run_on_change"),
        Command::ToggleRunOnChange,
    )
    .selected(graph_ctx.run_mode() == RunMode::OnChange)
    .show_icon(ui, theme, Icon::RunOnChange)
    .on_click(ui, move |click| raise(Command::ToggleRunOnChange, click));
}

fn right_wid(graph: GraphId) -> WidgetId {
    wid::pane_header(graph).with("right")
}

fn zoom_pill_wid(graph: GraphId) -> WidgetId {
    wid::pane_header(graph).with("zoom_pill")
}

pub(crate) fn events_chip_wid(graph: GraphId) -> WidgetId {
    wid::pane_header(graph).with("events")
}

pub(crate) fn run_chip_wid(graph: GraphId) -> WidgetId {
    wid::pane_header(graph).with("run")
}

#[cfg(test)]
mod tests;
