//! What a viewer writes over its picture: the one [`Toolbar`] at its foot, and the [`Readout`] every
//! other line stands on.

use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;

use lens::DisplayStretch;
use palantir::{
    Align, Button, Configure, ImageFilter, Layers, Menu, MenuItem, Panel, RgbaF32, Text, TextInput,
    TextWrap, VAlign, WidgetId, fmt,
};

use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::edit::stretch_home::StretchHome;
use crate::core::preferences::ViewerBg;
use crate::core::preferences::preference_edit::PreferenceEdit;
use crate::gui::format::percent::Percent;
use crate::gui::format::pixel_size::PixelSize;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::viewer_action::ViewerAction;
use crate::gui::pane::fill_chip;
use crate::gui::pane::image_viewer::glyph;
use crate::gui::pane::image_viewer::{self, ImageViewer, Shown};
use crate::gui::state::preview_store::FullView;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::Chip;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::pill;
use crate::gui::widgets::support;

/// The backdrops in the order the menu lists them, each by its name there.
const BACKDROPS: [(ViewerBg, &str); 4] = [
    (ViewerBg::Theme, "Canvas"),
    (ViewerBg::Black, "Black"),
    (ViewerBg::White, "White"),
    (ViewerBg::Checker, "Checkerboard"),
];

/// The narrowest pane whose bar has room for the image's size and format beside the node's name; in
/// a narrower one the name's tooltip says them.
const FACTS_PANE_W_MIN: f32 = 640.0;

/// The zoom's width floor: a gesture zooms from 2 % to 3200 %, written in five glyphs at most, so
/// the controls beside it stand still.
const ZOOM_GLYPHS: u8 = 5;

/// A viewer's one bar, centered at the pane's foot over the picture: what it shows, how it is
/// framed, how it is drawn, the pin and the window. Dark in both schemes, as a picture has none.
#[derive(Debug, Clone, Copy)]
pub(super) struct Toolbar<'a> {
    pub(super) viewer: &'a ImageViewer,
    pub(super) shown: Shown<'a>,
    /// `None` only while a viewer at fit waits for its first arranged pane.
    pub(super) zoom: Option<f32>,
}

impl Toolbar<'_> {
    pub(super) fn show(self, ui: &mut Ui) {
        let theme = self.shown.look.over_picture;
        let margin = theme.space.sm;
        let width_max = self
            .shown
            .size
            .map_or(f32::INFINITY, |pane| (pane.x - 2.0 * margin).max(0.0));
        let place = Panel::zstack()
            .id(self.wid("bar"))
            .align(Align::BOTTOM)
            .margin(margin)
            .max_width(width_max);
        pill::show(ui, theme, place, |ui| {
            self.name(ui);
            pill::rule(ui, theme);
            self.framing(ui);
            pill::rule(ui, theme);
            self.stretch_toggle(ui);
            self.filter_toggle(ui);
            self.backdrop(ui);
            // The following viewer moves on with the next node asked for; a pinned one is held.
            if self.viewer.target == ViewTarget::Active {
                let held = TabRef::Viewer(ViewTarget::Node(self.viewer.program_id));
                Chip::new(self.wid("pin"), "Pin — keep this tab on this node")
                    .show_icon(ui, theme, Icon::Pin)
                    .on_click(ui, move |_| UiAction::Pin(held));
            }
            let tab = TabRef::Viewer(self.viewer.target);
            let document = self.shown.ctx.document();
            fill_chip::show(ui, theme, self.wid("fill"), document, tab);
        });
    }

    fn wid(self, key: &'static str) -> WidgetId {
        toolbar_wid(self.viewer.target, key)
    }

    /// The node's name, cut where the bar would outgrow the pane, and the image's size and format.
    fn name(self, ui: &mut Ui) {
        let theme = self.shown.look.over_picture;
        let facts = ImageFacts(self.shown.view);
        let ctx = self.shown.ctx;
        let title =
            image_viewer::node_label(ctx.document(), ctx.app.library, self.viewer.program_id);
        let is_wide = self
            .shown
            .size
            .is_some_and(|pane| pane.x >= FACTS_PANE_W_MIN);
        let words = Panel::hstack()
            .id(self.wid("name"))
            .padding((theme.space.sm, 0.0))
            .gap(theme.space.sm)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                Text::new(fmt!(ui, "{title}"))
                    .style(&theme.text.body)
                    .text_wrap(TextWrap::Ellipsis)
                    .show(ui);
                if is_wide {
                    Text::new(fmt!(ui, "{facts}"))
                        .style(&theme.text.figure_muted)
                        .text_wrap(TextWrap::SingleLine)
                        .show(ui);
                }
            });
        let told = fmt!(ui, "{title} \u{b7} {facts}");
        support::tooltip_after(ui, &words, Some(told));
    }

    /// Fit, on while the picture follows the pane, and the zoom, which a press sets to 100 %.
    fn framing(self, ui: &mut Ui) {
        let (theme, target) = (self.shown.look.over_picture, self.viewer.target);
        let ask = move |action| move |_| UiAction::Viewer { target, action };
        Chip::new(self.wid("fit"), "Fit to view")
            .selected(self.viewer.view.is_none())
            .show_icon(ui, theme, Icon::Fit)
            .on_click(ui, ask(ViewerAction::Fit));
        let label = match self.zoom {
            Some(zoom) => fmt!(ui, "{}", Percent::new(zoom)),
            None => fmt!(ui, ""),
        };
        let width =
            support::figure_width(ui, &theme.text.figure, ZOOM_GLYPHS) + 2.0 * theme.space.xs;
        let zoom = Button::new(label)
            .id(self.wid("100"))
            .style(&support::readout_button(theme))
            .text_wrap(TextWrap::SingleLine)
            .padding((theme.space.xs, 0.0))
            .height(theme.icon.toolbar.side())
            .min_width(width)
            .focusable(false)
            .show(ui);
        support::tooltip_after(ui, &zoom, Some("Zoom — press for 100%"));
        zoom.on_click(ui, ask(ViewerAction::Actual));
    }

    /// The Display toggle: on while the node shows through the auto stretch. On a preview node a
    /// click sets its Display, one undo step, so the card and every viewer of the node agree; on
    /// any other it sets how the viewers show it. Disabled where a person may not set it
    /// ([`StretchHome::of`]).
    fn stretch_toggle(self, ui: &mut Ui) {
        let (document, program_id) = (self.shown.ctx.document(), self.viewer.program_id);
        let home = StretchHome::of(document, program_id);
        let auto = document.preview_stretch(program_id) == DisplayStretch::Auto;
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
        let chip = Chip::new(self.wid("stretch"), tooltip)
            .selected(auto)
            .disabled(home.is_none())
            .show_icon(ui, self.shown.look.over_picture, Icon::Stretch);
        if let Some(home) = home {
            chip.on_click(ui, move |_| UiAction::Document(home.set(to)));
        }
    }

    /// The nearest/bilinear magnification toggle: on while nearest is active.
    fn filter_toggle(self, ui: &mut Ui) {
        let nearest = self.shown.ctx.app.preferences.viewer.mag_filter == ImageFilter::Nearest;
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
            .show_icon(ui, self.shown.look.over_picture, Icon::Pixels)
            .on_click(ui, move |_| {
                UiAction::App(AppCommand::Prefer(PreferenceEdit::ViewerFilter(to)))
            });
    }

    /// The backdrop's swatch, which opens the list of them.
    fn backdrop(self, ui: &mut Ui) {
        let cur = self.shown.ctx.app.preferences.viewer.bg;
        let theme = self.shown.look.over_picture;
        // The canvas is the window's own, in the scheme it shows.
        let fill = glyph::flat_fill(self.shown.ctx.app.theme, cur);
        let chip = Chip::new(self.wid("backdrop"), "Backdrop").show(ui, theme, |ui, s, _| {
            glyph::swatch(ui, theme, s, fill);
        });
        Menu::below(&chip).show(ui, |ui| {
            for (bg, label) in BACKDROPS {
                MenuItem::new(label)
                    .selected(bg == cur)
                    .show(ui)
                    .on_click(ui, move |_| {
                        UiAction::App(AppCommand::Prefer(PreferenceEdit::ViewerBg(bg)))
                    });
            }
        });
    }
}

/// A shown image's size and pixel format, of the source.
#[derive(Debug, Clone, Copy)]
pub(super) struct ImageFacts<'a>(pub(super) FullView<'a>);

impl Display for ImageFacts<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let FullView {
            native_size,
            native_format,
            ..
        } = self.0;
        write!(f, "{} \u{b7} {native_format}", PixelSize(native_size))
    }
}

/// A part of `target`'s bar, `bar` being the whole of it.
pub(super) fn toolbar_wid(target: ViewTarget, key: &'static str) -> WidgetId {
    WidgetId::from_hash(("darkroom.image_viewer.toolbar", target, key))
}

/// A line of `text` in `ink` on a bar's glass, as tall as a bar and cut with an ellipsis past
/// `max_width`: every line the viewer writes over its pane. `panel` carries its id and place.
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
            .height(pill::height(theme))
            .max_width(max_width)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                pill::glass(ui, theme);
                let style = theme.text.body.with_color(ink);
                Text::new(text)
                    .style(&style)
                    .margin((theme.space.md, 0.0))
                    .text_wrap(TextWrap::Ellipsis)
                    .show(ui);
            });
    }
}
