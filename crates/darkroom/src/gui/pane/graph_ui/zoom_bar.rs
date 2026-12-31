//! The zoom of a graph pane on a glass bar at the canvas's lower right: Zoom to Fit, the zoom
//! itself, which opens the camera's commands, and the chip that gives the pane the window.

use palantir::{
    Align, Button, Configure, CursorIcon, FontFamily, Menu, Panel, Sense, TextRun, TextStyle,
    TextWrap, fmt,
};

use crate::core::document::tab_ref::TabRef;
use crate::gui::command::Command;
use crate::gui::command_menu::{self, Unavailable, ZOOM_MENU};
use crate::gui::format::percent::Percent;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::fill_chip;
use crate::gui::pane::graph_ui::handle;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::{pill, support};

/// Record the bar over the lower right of the stack being recorded.
pub(super) fn show(ui: &mut Ui, graph_ctx: GraphCtx<'_>) {
    let (graph, theme) = (graph_ctx.graph(), graph_ctx.theme());
    let place = Panel::zstack()
        .id(wid::zoom_bar(graph))
        .align(Align::BOTTOM_RIGHT)
        .margin(theme.space.sm);
    pill::show(ui, theme, place, |ui| {
        Chip::command(wid::zoom_bar(graph).with("fit"), Command::ZoomToFit)
            .show_icon(ui, theme, Icon::Fit)
            .on_click(ui, move |click| UiAction::PaneCommand {
                graph,
                command: Command::ZoomToFit,
                at: click.at,
            });
        zoom_control(ui, graph_ctx);
        let chip = wid::zoom_bar(graph).with("fill");
        fill_chip::show(ui, theme, chip, graph_ctx.document(), TabRef::Graph(graph));
    });
}

/// The zoom as a control: the camera's zoom in the monospace face, one width whatever its
/// figures, which opens the camera's commands beside itself on a click. A drag on it is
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
        .style(&support::readout_button(theme))
        // Measured to fit its widest label exactly, which a truncating label can cut at the last
        // glyph over a rounding.
        .text_wrap(TextWrap::SingleLine)
        // Its own padding, which the width counts, in place of the theme's.
        .padding((theme.space.sm, 0.0))
        // As tall as the chip beside it.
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

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use palantir::ColorScheme;
    use scenarium::GraphId;

    use crate::core::document::internals::DocumentFixture;
    use crate::gui::pane::graph_ui::canvas;
    use crate::gui::pane::graph_ui::wid;
    use crate::gui::theme::Theme;

    /// The bar floats a margin inside the canvas's lower right corner, and the canvas fills the pane:
    /// the main graph's has no band. Its zoom lists the camera's commands, each raising its framing of
    /// the pane it sits on, and its chip raises Zoom to Fit.
    #[test]
    fn the_bar_sits_at_the_lower_right_and_frames_its_pane() {
        use crate::gui::app::session::test_internals::SessionHarness;
        use crate::gui::command::Command;

        let mut h = SessionHarness::new(DocumentFixture::probes(1));
        h.prime(2);
        assert_eq!(h.ui.rect(wid::pane_header(GraphId::Main)), None);
        let bar = h.ui.rect(wid::zoom_bar(GraphId::Main)).expect("the bar");
        let canvas =
            h.ui.rect(canvas::outer_wid(GraphId::Main))
                .expect("the canvas");
        let margin = Theme::new(ColorScheme::Dark).space.sm;
        assert_eq!(bar.max(), canvas.max() - Vec2::splat(margin));
        let zoom = h.ui.rect(wid::zoom_control(GraphId::Main)).unwrap();
        assert!(
            h.ui.widgets(Some("100%"))
                .iter()
                .any(|widget| widget.text == "100%")
        );

        h.ui.click(zoom.center());
        h.frame();
        h.prime(2);
        let label = Command::ZoomToFit.spec().label;
        let row =
            h.ui.widgets(Some(label))
                .into_iter()
                .find(|widget| widget.text.starts_with(label))
                .expect("the zoom control lists Zoom to Fit");
        h.ui.click(row.id);
        let before = h.session.open.document().main_view.viewport;
        h.frame();
        let fitted = h.session.open.document().main_view.viewport;
        assert_ne!(fitted, before);

        let viewport = &mut h.session.open.document_mut().main_view.viewport;
        viewport.pan += Vec2::new(300.0, 0.0);
        h.prime(2);
        h.ui.click(wid::zoom_bar(GraphId::Main).with("fit"));
        h.prime(2);
        assert_eq!(h.session.open.document().main_view.viewport, fitted);
    }

    /// A drag on the zoom control zooms the camera, 200 px right from 100 % to 200 %, then 400 px
    /// down from there to 50 %, and opens no menu; its width holds while its figures go from four
    /// glyphs to three.
    #[test]
    fn a_drag_on_the_zoom_control_zooms_and_holds_its_width() {
        use palantir::PointerButton;

        use crate::gui::app::session::test_internals::SessionHarness;
        use crate::gui::command::Command;

        let mut h = SessionHarness::new(DocumentFixture::probes(1));
        h.prime(2);
        let control = h.ui.rect(wid::zoom_control(GraphId::Main)).unwrap();
        let drag = |h: &mut SessionHarness, by: Vec2| {
            let at = control.center();
            h.ui.press(at, PointerButton::Left);
            h.frame();
            h.ui.drag_to(at + by);
            h.prime(2);
            h.ui.release(PointerButton::Left);
            h.prime(2);
            h.session.open.document().main_view.viewport.zoom
        };
        assert_eq!(drag(&mut h, Vec2::new(200.0, 0.0)), 2.0);
        assert_eq!(drag(&mut h, Vec2::new(0.0, 400.0)), 0.5);
        let label = Command::ZoomToFit.spec().label;
        assert!(
            !h.ui
                .widgets(Some(label))
                .iter()
                .any(|widget| widget.text.starts_with(label)),
            "a drag opens no menu"
        );
        assert!(
            h.ui.widgets(Some("50%"))
                .iter()
                .any(|widget| widget.text == "50%")
        );
        let after = h.ui.rect(wid::zoom_control(GraphId::Main)).unwrap();
        assert_eq!(after.size, control.size);
    }

    /// Esc on a held zoom drag puts the camera back and ends the drag, though the button stays down,
    /// and leaves the selection, which it clears once nothing is held.
    #[test]
    fn esc_on_a_held_zoom_drag_ends_it_and_keeps_the_selection() {
        use palantir::{Key, PointerButton};

        use crate::core::document::item_id::ItemId;
        use crate::gui::app::session::test_internals::SessionHarness;

        let mut fixture = DocumentFixture::probes(1);
        let node = *fixture
            .document
            .main_view
            .node_placements
            .keys()
            .next()
            .unwrap();
        fixture
            .document
            .main_view
            .selected
            .insert(ItemId::Node(node));
        let mut h = SessionHarness::new(fixture);
        h.prime(2);
        let start = h.session.open.document().main_view.viewport;
        let view = |h: &SessionHarness| {
            let view = &h.session.open.document().main_view;
            (view.viewport, view.selected.contains(&ItemId::Node(node)))
        };
        let at =
            h.ui.rect(wid::zoom_control(GraphId::Main))
                .unwrap()
                .center();
        h.ui.press(at, PointerButton::Left);
        h.frame();
        h.ui.drag_to(at + Vec2::new(200.0, 0.0));
        h.prime(2);
        assert_eq!(view(&h).0.zoom, 2.0);

        h.ui.key(Key::Escape);
        h.prime(2);
        assert_eq!(view(&h), (start, true));
        h.ui.drag_to(at + Vec2::new(400.0, 0.0));
        h.prime(2);
        assert_eq!(view(&h), (start, true), "the drag is over");
        h.ui.release(PointerButton::Left);
        h.prime(2);
        h.ui.key(Key::Escape);
        h.prime(2);
        assert_eq!(view(&h), (start, false));
    }
}
