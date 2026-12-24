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

use common::FloatExt;
use palantir::{
    Align, Button, ClipMode, Configure, CursorIcon, FontFamily, FontWeight, Menu, Panel, Sense,
    SizeSpec, Sizing, Spacing, Text, TextRun, TextStyle, TextWrap, Ui, VAlign, WidgetId, fmt,
};
use scenarium::GraphId;

use crate::core::document::viewport::Viewport;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::io::preferences::run_mode::RunMode;
use crate::gui::command::menu::{RUN_MENU, Unavailable, ZOOM_MENU};
use crate::gui::command::{Command, menu};
use crate::gui::format::percent::Percent;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::gesture::pan_zoom;
use crate::gui::pane::graph_ui::pane_header::library_actions::LibraryActions;
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::{pill, support};

/// What the header keeps across frames: what it asks of the library, and a zoom drag's start.
#[derive(Debug, Default)]
pub(crate) struct PaneHeader {
    library: LibraryActions,
    zoom_scrub: Option<Viewport>,
}

impl PaneHeader {
    pub(super) fn show(&mut self, ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
        let graph = stage.ctx.graph();
        let theme = stage.ctx.theme();
        let margin = theme.space.sm;
        // The right side stands alone, so it never gives way; the controls' pill
        // takes what the band leaves it as of last frame's layout, where the pane's name gives way
        // first and the pill clips what still runs past it. Refused: both in one row, which
        // shares a shortfall among its children and squeezes the zoom too.
        let last_w = |id: WidgetId| ui.response_for(id).layout_rect.map(|rect| rect.size.w);
        let controls_w_max = last_w(band_wid(graph)).map_or(f32::INFINITY, |band_w| {
            let right_w = last_w(right_wid(graph)).unwrap_or(0.0);
            (band_w - 3.0 * margin - right_w).max(0.0)
        });
        // A band with no sense of its own: between the pills a press reaches the canvas.
        Panel::zstack()
            .id(band_wid(graph))
            .size(SizeSpec::FILL_W)
            .padding(Spacing::new(margin, margin, margin, 0.0))
            .show(ui, |ui| {
                let controls = Panel::hstack()
                    .id(band_wid(graph).with("controls"))
                    .align(Align::TOP_LEFT)
                    .child_align(VAlign::Center);
                pill::dress(controls, theme)
                    .max_size((controls_w_max, f32::INFINITY))
                    .clip(ClipMode::Rounded)
                    .show(ui, |ui| {
                        run_controls(ui, stage);
                        Panel::hstack()
                            .id(band_wid(graph).with("path"))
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
                                    crumbs::show(ui, stage, compound, &mut self.library);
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
                                .id(band_wid(graph).with("actions"))
                                .child_align(VAlign::Center);
                            pill::dress(actions, theme).show(ui, |ui| {
                                self.library.show(ui, stage, compound);
                            });
                        }
                        let zoom = Panel::hstack().id(zoom_pill_wid(graph));
                        pill::dress(zoom, theme)
                            .show(ui, |ui| zoom_control(ui, stage, &mut self.zoom_scrub));
                    });
            });
    }
}

pub(crate) const MAIN: &str = "Main";

/// The run chip, the event loop's and Run on Change's: Run while idle, Cancel Run while a run is
/// in flight.
fn run_controls(ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>) {
    let (graph_ctx, out) = (stage.ctx, &mut *stage.out);
    let (graph, theme) = (graph_ctx.graph(), graph_ctx.theme());
    let activity = graph_ctx.run_state().activity();
    let running = activity.is_executing();
    let run = if running {
        Command::CancelRun
    } else {
        Command::Run
    };
    // Run alone idles with a status-colored glyph; the event loop's sits muted beside it.
    if Chip::command(run_chip_wid(graph), run)
        .selected(running)
        .idle_glyph(theme.status.success)
        .ink(theme.status.busy)
        .show_icon(ui, theme, Icon::Run)
    {
        run.raise(ui, graph_ctx, out);
    }
    Menu::context(&ui.response_for(run_chip_wid(graph))).show(ui, |ui| {
        menu::record(ui, RUN_MENU, graph_ctx, out, Unavailable::Greyed);
    });
    if Chip::command(band_wid(graph).with("events"), Command::ToggleEvents)
        .selected(activity.event_loop_active())
        .ink(theme.status.busy)
        .show_icon(ui, theme, Icon::RunEvents)
    {
        Command::ToggleEvents.raise(ui, graph_ctx, out);
    }
    // A preference, not a run in flight: the accent's on state, as a toggle's.
    if Chip::command(
        band_wid(graph).with("run_on_change"),
        Command::ToggleRunOnChange,
    )
    .selected(graph_ctx.run_mode() == RunMode::OnChange)
    .show_icon(ui, theme, Icon::RunOnChange)
    {
        Command::ToggleRunOnChange.raise(ui, graph_ctx, out);
    }
}

/// The zoom as a control: the camera's zoom in the monospace face, one width whatever its
/// figures, which opens the camera's commands below itself on a click and zooms about the pane's
/// center while dragged ([`pan_zoom::scrub_target`]), from the camera `scrub` holds since the
/// drag latched. A drag ends without the click, so it opens no menu.
fn zoom_control(ui: &mut Ui, stage: &mut Stage<'_, GraphCtx<'_>>, scrub: &mut Option<Viewport>) {
    let (graph_ctx, out) = (stage.ctx, &mut *stage.out);
    let (graph, theme) = (graph_ctx.graph(), graph_ctx.theme());
    let wid = zoom_control_wid(graph);
    let style = TextStyle {
        family: FontFamily::MONO,
        ..ui.theme().text
    };
    let label_w = ui
        .probe_text(TextRun::new(WIDEST_ZOOM, style.font()))
        .size()
        .w;
    let viewport = graph_ctx.view().viewport;
    let zoom = Percent::new(viewport.zoom);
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
    match control.left.drag.delta() {
        Some(travel) => {
            let anchor = *scrub.get_or_insert(viewport);
            if let Some(pane) = canvas::size(ui, graph) {
                let to = pan_zoom::scrub_target(anchor, travel, pane);
                // The camera gesture's test: the zoom-about-center algebra leaves last-bit noise.
                if !(to.pan.approximately_eq(viewport.pan)
                    && to.zoom.approximately_eq(viewport.zoom))
                {
                    out.push_graph(graph, GraphIntent::SetViewport { to });
                }
            }
        }
        None => *scrub = None,
    }
    if control.hovered() || scrub.is_some() {
        ui.request_cursor(CursorIcon::Move);
    }
    Menu::below(&control).show(ui, |ui| {
        menu::record(ui, ZOOM_MENU, graph_ctx, out, Unavailable::Greyed);
    });
}

/// The widest label the zoom shows: `Percent` writes the canvas's 10 % to 500 % in three or four
/// glyphs, and the percent sign is measured with them, as it need not advance as a figure does.
const WIDEST_ZOOM: &str = "500%";

fn band_wid(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header", graph))
}

fn right_wid(graph: GraphId) -> WidgetId {
    band_wid(graph).with("right")
}

fn zoom_pill_wid(graph: GraphId) -> WidgetId {
    band_wid(graph).with("zoom_pill")
}

pub(crate) fn run_chip_wid(graph: GraphId) -> WidgetId {
    band_wid(graph).with("run")
}

pub(crate) fn zoom_control_wid(graph: GraphId) -> WidgetId {
    band_wid(graph).with("zoom")
}

#[cfg(test)]
mod tests;
