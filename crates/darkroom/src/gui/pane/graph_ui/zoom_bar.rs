//! The zoom of a graph pane, as a control floating over its canvas.

use palantir::{
    Button, Configure, CursorIcon, FontFamily, Menu, Sense, TextRun, TextStyle, TextWrap, fmt,
};

use crate::gui::command_menu::{self, Unavailable, ZOOM_MENU};
use crate::gui::format::percent::Percent;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::{handle, wid};
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

/// The zoom as a control: the camera's zoom in the monospace face, one width whatever its
/// figures, which opens the camera's commands below itself on a click. A drag on it is
/// [`CameraGesture`](crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::CameraGesture)'s;
/// it ends without the click, so it opens no menu.
pub(super) fn zoom_control(ui: &mut Ui, graph_ctx: GraphCtx<'_>) {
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
        .style(&theme.readout_button)
        // Measured to fit its widest label exactly, which a truncating label can cut at the last
        // glyph over a rounding.
        .text_wrap(TextWrap::SingleLine)
        // Its own padding, which the width counts, in place of the theme's.
        .padding((theme.space.sm, 0.0))
        // As tall as a chip, so its pill lines up with the controls' pill.
        .size((label_w + 2.0 * theme.space.sm, theme.icon.toolbar.side()))
        .sense(Sense::CLICK | Sense::DRAG)
        .focusable(false)
        .show(ui);
    support::tooltip_after(ui, &control, Some("Zoom — drag to zoom"));
    if control.is_hovered() || control.left.travel().is_some() {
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
