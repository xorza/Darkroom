//! The band floating over the top of every graph pane: the run's controls and the path of names
//! from the main graph down to the pane (with a compound's count of uses and standing) on one pill;
//! at the right a compound's actions on a pill, and the zoom, which opens the camera's commands, on
//! a pill of its own.
//!
//! - **Pills floating over the canvas**, the viewer's toolbar pills at their alpha, so the tab
//!   strip sits on the pane it names. As Blender's Region Overlap draws an editor's toolbar and
//!   sidebar over its main region
//!   ([preferences](https://docs.blender.org/manual/en/latest/editors/preferences/interface.html)).
//!   Refused: a band fixed above the canvas, which set the tabs apart from their pane. Cost: the
//!   pills cover the nodes under them; between them a press reaches the canvas.

mod crumbs;
mod library_actions;

use palantir::{
    Align, Button, Click, ClipMode, Configure, CursorIcon, FontFamily, FontWeight, Menu, Panel,
    Sense, SizeSpec, Sizing, Spacing, Text, TextRun, TextStyle, TextWrap, VAlign, WidgetId, fmt,
};
use scenarium::{GraphId, RunKind};

use crate::core::io::preferences::run_mode::RunMode;
use crate::gui::command::Command;
use crate::gui::command_menu::{self, RUN_MENU, Unavailable, ZOOM_MENU};
use crate::gui::format::percent::Percent;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::handle;
use crate::gui::pane::graph_ui::pane_header::library_actions::LibraryActions;
use crate::gui::pane::graph_ui::wid;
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
                let controls = Panel::hstack()
                    .id(wid::pane_header(graph).with("controls"))
                    .align(Align::TOP_LEFT)
                    .child_align(VAlign::Center);
                pill::dress(controls, theme)
                    .max_size((controls_w_max, f32::INFINITY))
                    .clip(ClipMode::Rounded)
                    .show(ui, |ui| {
                        run_controls(ui, graph_ctx);
                        Panel::hstack()
                            .id(wid::pane_header(graph).with("path"))
                            .padding(Spacing::xy(theme.space.xs, 0.0))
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
                            let actions = Panel::hstack()
                                .id(wid::pane_header(graph).with("actions"))
                                .child_align(VAlign::Center);
                            pill::dress(actions, theme).show(ui, |ui| {
                                self.library.show(ui, graph_ctx, compound);
                            });
                        }
                        let zoom = Panel::hstack().id(zoom_pill_wid(graph));
                        pill::dress(zoom, theme).show(ui, |ui| zoom_control(ui, graph_ctx));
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

/// The zoom as a control: the camera's zoom in the monospace face, one width whatever its
/// figures, which opens the camera's commands below itself on a click. A drag on it is
/// [`CameraGesture`](crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::CameraGesture)'s;
/// it ends without the click, so it opens no menu.
fn zoom_control(ui: &mut Ui, graph_ctx: GraphCtx<'_>) {
    let (graph, theme) = (graph_ctx.graph(), graph_ctx.theme());
    let wid = wid::zoom_control(graph);
    let style = TextStyle {
        family: FontFamily::MONO,
        ..ui.theme().text
    };
    let label_w = ui
        .probe_text(TextRun::new(WIDEST_ZOOM, style.font()))
        .size()
        .w;
    let zoom = Percent::new(graph_ctx.view().viewport.zoom);
    let control = Button::new()
        .id(wid)
        .label(fmt!(ui, "{zoom}"))
        .style(&theme.mono_button)
        // Measured to fit its widest label exactly, which a truncating label can cut at the last
        // glyph over a rounding.
        .text_wrap(TextWrap::SingleLine)
        // Its own padding, which the width counts, in place of the theme's.
        .padding(Spacing::xy(theme.space.sm, 0.0))
        // As tall as a chip, so its pill lines up with the controls' pill.
        .size((
            Sizing::fixed(label_w + 2.0 * theme.space.sm),
            Sizing::fixed(theme.icon.toolbar.side()),
        ))
        .sense(Sense::CLICK | Sense::DRAG)
        .focusable(false)
        .show(ui);
    support::tooltip_after(ui, &control, Some("Zoom — drag to zoom"));
    if control.hovered() || control.left.travel().is_some() {
        ui.request_cursor(CursorIcon::Move);
    }
    handle::drags(ui, control, graph, Grip::Zoom);
    Menu::below(&control).show(ui, |ui| {
        command_menu::record(
            ui,
            ZOOM_MENU,
            graph_ctx,
            Unavailable::Greyed,
            move |command, click| UiAction::PaneCommand {
                graph,
                command,
                at: click.at,
            },
        );
    });
}

/// The widest label the zoom shows: `Percent` writes the canvas's 10 % to 500 % in three or four
/// glyphs, and the percent sign is measured with them, as it need not advance as a figure does.
const WIDEST_ZOOM: &str = "500%";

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
