//! What a viewer writes over its picture: the one [`Toolbar`] at its foot, and the [`Readout`] every
//! other line stands on.

use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;

use lens::{Choice, DisplayStretch};
use palantir::{
    Align, Button, Configure, ImageFilter, Layers, Menu, MenuItem, Panel, RgbaF32, Sense, SizeSpec,
    Sizing, Text, TextInput, TextStyle, TextWrap, VAlign, WidgetId, fmt,
};
use scenarium::{Binding, InputPort, NodeAddr, ProgramId};

use crate::core::document::Document;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::io::preferences::ViewerBg;
use crate::core::io::preferences::preference_edit::PreferenceEdit;
use crate::core::preview_func;
use crate::gui::format::percent::Percent;
use crate::gui::format::pixel_size::PixelSize;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::viewer_action::ViewerAction;
use crate::gui::pane::fill_chip;
use crate::gui::pane::image_viewer::glyph;
use crate::gui::pane::image_viewer::{self, ImageViewer, Shown};
use crate::gui::state::preview_store::DrawableImage;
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
            .max_size((width_max, f32::INFINITY));
        pill::show(ui, theme, place, |ui| {
            self.name(ui);
            pill::rule(ui, theme, "framing_rule");
            self.framing(ui);
            pill::rule(ui, theme, "drawing_rule");
            self.stretch_toggle(ui);
            self.filter_toggle(ui);
            self.backdrop(ui);
            // The following viewer moves on with the next node asked for; a pinned one is held.
            if self.viewer.target == ViewTarget::Active {
                let held = TabRef::Viewer(ViewTarget::Node(self.viewer.program_id));
                Chip::new(self.wid("pin"), "Pin — keep this node in its own tab")
                    .show_icon(ui, theme, Icon::Pin)
                    .on_click(ui, move |_| UiAction::navigate(Navigation::Show(held)));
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
        let facts = ImageFacts(self.shown.view.image());
        let ctx = self.shown.ctx;
        let title = image_viewer::node_label(ctx.document(), ctx.library(), self.viewer.program_id);
        let is_wide = self
            .shown
            .size
            .is_some_and(|pane| pane.x >= FACTS_PANE_W_MIN);
        let words = Panel::hstack()
            .id(self.wid("name"))
            .size(SizeSpec::HUG)
            .padding((theme.space.sm, 0.0))
            .gap(theme.space.sm)
            .child_align(VAlign::Center)
            .sense(Sense::HOVER)
            .show(ui, |ui| {
                let style = support::colored_text(ui, theme.ink.text, theme.font.body);
                Text::new(fmt!(ui, "{title}"))
                    .style(&style)
                    .text_wrap(TextWrap::Ellipsis)
                    .show(ui);
                if is_wide {
                    let style = TextStyle {
                        color: theme.ink.muted,
                        ..support::mono_text(ui, theme.font.body)
                    };
                    Text::new(fmt!(ui, "{facts}"))
                        .style(&style)
                        .text_wrap(TextWrap::SingleLine)
                        .show(ui);
                }
            })
            .response;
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
        let style = support::mono_text(ui, theme.font.body);
        let width = support::figure_width(ui, &style, ZOOM_GLYPHS) + 2.0 * theme.space.xs;
        let zoom = Button::new()
            .id(self.wid("100"))
            .label(label)
            .style(&support::readout_button(theme))
            .text_wrap(TextWrap::SingleLine)
            .padding((theme.space.xs, 0.0))
            .size((Sizing::HUG, theme.icon.toolbar.side()))
            .min_size((width, 0.0))
            .focusable(false)
            .show(ui);
        support::tooltip_after(ui, &zoom, Some("Zoom — press for 100%"));
        zoom.on_click(ui, ask(ViewerAction::Actual));
    }

    /// The Display toggle: on while the node shows through the auto stretch. On a preview node a
    /// click sets its Display, one undo step, so the card and every viewer of the node agree, and
    /// it is disabled where the node takes no edit; on any other it sets how the viewers show it.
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
        let read_only = matches!(
            home,
            StretchHome::Display {
                read_only: true,
                ..
            }
        );
        Chip::new(self.wid("stretch"), tooltip)
            .selected(auto)
            .disabled(read_only)
            .show_icon(ui, self.shown.look.over_picture, Icon::Stretch)
            .on_click(ui, move |_| match home {
                StretchHome::Display { node, .. } => {
                    let port = InputPort::new(node.node_id, preview_func::DISPLAY_PORT);
                    let to = Binding::Const(to.to_const());
                    UiAction::edit(node.graph, GraphIntent::set_input(port, to))
                }
                StretchHome::View(program_id) => UiAction::navigate(Navigation::StretchView {
                    program_id,
                    stretch: to,
                }),
            });
    }

    /// The nearest/bilinear magnification toggle: on while nearest is active.
    fn filter_toggle(self, ui: &mut Ui) {
        let nearest = self.shown.look.preferences.mag_filter == ImageFilter::Nearest;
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
        let cur = self.shown.look.preferences.bg;
        let theme = self.shown.look.over_picture;
        // The canvas is the window's own, in the scheme it shows.
        let fill = glyph::flat_fill(self.shown.ctx.theme(), cur);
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

/// Where the stretch a viewer shows is kept.
#[derive(Debug, Clone, Copy)]
enum StretchHome {
    /// A preview node's Display input.
    Display {
        node: NodeAddr,
        /// Whether the node's graph takes no edit, so the stretch is not to be set.
        read_only: bool,
    },
    /// The document's view state, for a node with no Display.
    View(ProgramId),
}

impl StretchHome {
    fn of(document: &Document, program_id: ProgramId) -> Self {
        if !document.holds_preview_node(program_id) {
            return Self::View(program_id);
        }
        let graph = document
            .graphs
            .graph_at(program_id.path())
            .expect("a viewer tab's path is in the set");
        Self::Display {
            node: NodeAddr::new(graph, program_id.node_id()),
            read_only: document.read_only(graph).is_some(),
        }
    }
}

/// A shown image's size and pixel format, of the source.
#[derive(Debug, Clone, Copy)]
pub(super) struct ImageFacts<'a>(pub(super) &'a DrawableImage);

impl Display for ImageFacts<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let DrawableImage {
            native_size,
            native_format,
            ..
        } = self.0;
        write!(f, "{} \u{b7} {native_format}", PixelSize(*native_size))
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
