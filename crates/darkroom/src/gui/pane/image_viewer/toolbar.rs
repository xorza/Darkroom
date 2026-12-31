//! The viewer's overlay: the readout pill, the backdrop roster the control panel loops over, and
//! the one toggle with a state of its own.
//!
//! The panel's layout stays on [`ImageViewer`](crate::gui::pane::image_viewer::ImageViewer),
//! which reads and writes the viewer's framing; everything it stamps out is here.

use lens::{Choice, DisplayStretch};
use palantir::{
    Configure, ImageFilter, Layers, Panel, RgbaF32, Sizing, Text, TextInput, TextWrap, VAlign,
    WidgetId,
};
use scenarium::{Binding, InputPort};

use crate::core::document::view_target::ViewTarget;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::io::preferences::ViewerBg;
use crate::core::io::preferences::preference_edit::PreferenceEdit;
use crate::core::preview_func;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::pane::image_viewer::{PreviewDisplay, StretchHome};
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::pill;
use crate::gui::widgets::support;

/// The backdrop radio roster — mode, widget-id key, tooltip — the one
/// table behind the controls loop and the swatch ids.
pub(super) const BACKDROPS: [(ViewerBg, &str, &str); 4] = [
    (ViewerBg::Theme, "bg_theme", "Theme background"),
    (ViewerBg::Black, "bg_black", "Black background"),
    (ViewerBg::White, "bg_white", "White background"),
    (ViewerBg::Checker, "bg_checker", "Checkerboard background"),
];

/// One viewer's control panel as its widgets are stamped out: the tab's target keying their ids,
/// and the theme they paint with.
#[derive(Debug, Clone, Copy)]
pub(super) struct Controls<'a> {
    pub(super) target: ViewTarget,
    pub(super) theme: &'a Theme,
}

impl Controls<'_> {
    pub(super) fn wid(self, key: &'static str) -> WidgetId {
        controls_wid(self.target, key)
    }

    /// The nearest/bilinear magnification toggle: accent-filled while nearest is active.
    pub(super) fn filter_toggle(self, ui: &mut Ui, filter: ImageFilter) {
        let nearest = filter == ImageFilter::Nearest;
        let (tooltip, to) = if nearest {
            (
                "Zoom-in sampling: nearest — click for bilinear",
                ImageFilter::Linear,
            )
        } else {
            (
                "Zoom-in sampling: bilinear — click for nearest",
                ImageFilter::Nearest,
            )
        };
        Chip::new(self.wid("filter"), tooltip)
            .selected(nearest)
            .show_icon(ui, self.theme, Icon::Pixels)
            .on_click(ui, move |_| {
                UiAction::App(AppCommand::Prefer(PreferenceEdit::ViewerFilter(to)))
            });
    }

    /// The Display toggle: on while the node shows through the auto stretch. On a preview node a
    /// click sets its Display, one undo step, so the card and every viewer of the node agree, and
    /// it is disabled where the node takes no edit; on any other it sets how the viewers show it.
    pub(super) fn stretch_toggle(self, ui: &mut Ui, display: PreviewDisplay) {
        let auto = display.stretch == DisplayStretch::Auto;
        let (tooltip, to) = if auto {
            (
                "Display: auto stretch — click for linear",
                DisplayStretch::Linear,
            )
        } else {
            (
                "Display: linear — click for an auto stretch",
                DisplayStretch::Auto,
            )
        };
        let read_only = matches!(
            display.home,
            StretchHome::Display {
                read_only: true,
                ..
            }
        );
        Chip::new(self.wid("stretch"), tooltip)
            .selected(auto)
            .disabled(read_only)
            .show_icon(ui, self.theme, Icon::Stretch)
            .on_click(ui, move |_| match display.home {
                StretchHome::Display { node, .. } => {
                    let port = InputPort::new(node.node_id, preview_func::DISPLAY_PORT);
                    let to = Binding::Const(to.to_const());
                    UiAction::edit(node.graph, GraphIntent::set_input(port, to))
                }
                StretchHome::View(program_id) => UiAction::Document(DocumentRequest::StretchView {
                    program_id,
                    stretch: to,
                }),
            });
    }
}

/// [`Controls::wid`] for `target`'s panel, read without building one.
pub(super) fn controls_wid(target: ViewTarget, key: &'static str) -> WidgetId {
    WidgetId::from_hash(("darkroom.image_viewer.controls", target, key))
}

/// A readout pill, the text sibling of the toolbar pills at their height: dresses `panel`
/// (caller-configured id and placement) in the shared pill chrome around one line of `text` in
/// `ink`, cut with an ellipsis past `max_width`. Every line the viewer writes over its pane.
#[derive(Debug)]
pub(super) struct Readout<'a> {
    pub(super) panel: Panel<Layers>,
    pub(super) text: TextInput<'a>,
    pub(super) ink: RgbaF32,
    pub(super) max_width: f32,
}

impl Readout<'_> {
    pub(super) fn show(self, ui: &mut Ui, theme: &Theme) {
        let Self {
            panel,
            text,
            ink,
            max_width,
        } = self;
        panel
            .size((Sizing::HUG, pill::height(theme)))
            .max_size((max_width, f32::INFINITY))
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                pill::glass(ui, theme);
                let style = support::colored_text(ui, ink, theme.font.body);
                Text::new(text)
                    .style(&style)
                    .margin((theme.space.md, 0.0))
                    .text_wrap(TextWrap::Ellipsis)
                    .show(ui);
            });
    }
}
