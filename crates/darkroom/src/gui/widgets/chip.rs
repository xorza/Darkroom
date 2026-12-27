//! [`Chip`]: the square glyph button a toolbar pill carries.

use crate::gui::ui_action::Ui;
use palantir::{
    Button, ButtonTheme, Chrome, Configure, Corners, Rect, RgbaF32, Shortcut, StatefulLook,
    TextInput, TextStyleOverrides, WidgetId, WidgetLook, fmt,
};

use crate::gui::command::Command;
use crate::gui::theme::Theme;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::support;

/// One square chip button riding a group pill: an opaque rounded chip whose icon is painted by a
/// caller closure in the ink the chip's state resolves, with a hover tooltip. Momentary by default:
/// a neutral fill lifting on hover, a muted glyph that lights in the chip's ink under the pointer.
/// [`selected`](Self::selected) shows its on state, as an [`IconButton`]'s does. Builder chain
/// ending in [`show`](Self::show), like a palantir widget.
///
/// [`IconButton`]: crate::gui::widgets::icon_button::IconButton
#[derive(Debug)]
pub(crate) struct Chip {
    wid: WidgetId,
    tooltip: &'static str,
    shortcut: Option<Shortcut>,
    selected: bool,
    disabled: bool,
    idle_glyph: Option<RgbaF32>,
    ink: Option<RgbaF32>,
}

impl Chip {
    pub(crate) const fn new(wid: WidgetId, tooltip: &'static str) -> Self {
        Self {
            wid,
            tooltip,
            shortcut: None,
            selected: false,
            disabled: false,
            idle_glyph: None,
            ink: None,
        }
    }

    /// A chip that raises `command`: its tooltip is the command's label, then its chord,
    /// "Run · Ctrl+R".
    pub(crate) const fn command(wid: WidgetId, command: Command) -> Self {
        Self {
            wid,
            tooltip: command.spec().label,
            shortcut: command.keys(),
            selected: false,
            disabled: false,
            idle_glyph: None,
            ink: None,
        }
    }

    /// Whether the chip shows its on state: a wash of its ink under a glyph in it. Default `false`.
    pub(crate) const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Whether the chip answers nothing, its glyph in the disabled ink. Default `false`.
    pub(crate) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Glyph ink while off. Default: the muted ink, lighting in the chip's ink under the pointer.
    pub(crate) const fn idle_glyph(mut self, color: RgbaF32) -> Self {
        self.idle_glyph = Some(color);
        self
    }

    /// The chip's ink: its glyph while on or under the pointer, and the wash behind it while on.
    /// Default: the accent.
    pub(crate) const fn ink(mut self, color: RgbaF32) -> Self {
        self.ink = Some(color);
        self
    }

    pub(crate) fn show_icon(self, ui: &mut Ui, theme: &Theme, icon: Icon) -> bool {
        let toolbar = theme.icon.toolbar;
        self.show(ui, theme, |ui, _, color| {
            let (inset, side) = (toolbar.inset, toolbar.icon);
            icon.draw(ui, Rect::new(inset, inset, side, side), color);
        })
    }

    /// Draw the chip; returns whether it was clicked this frame.
    pub(crate) fn show(
        self,
        ui: &mut Ui,
        theme: &Theme,
        draw_glyph: impl FnOnce(&mut Ui, f32, RgbaF32),
    ) -> bool {
        let s = theme.icon.toolbar.side();
        let style = self.style(theme);
        let button = Button::new()
            .id(self.wid)
            .size(s)
            .focusable(false)
            .style(&style)
            .selected(self.selected)
            .disabled(self.disabled)
            .show_with(ui, |ui, text| draw_glyph(ui, s, text.color));
        let clicked = button.response.clicked();
        let tooltip: TextInput<'_> = match self.shortcut {
            Some(shortcut) => fmt!(ui, "{} \u{b7} {shortcut}", self.tooltip).into(),
            None => self.tooltip.into(),
        };
        support::tooltip_after(ui, &button.response, Some(tooltip));
        clicked
    }

    /// The chip's looks: off, the card's fill lifting under the pointer under the idle glyph;
    /// on, the wash of its ink under a glyph in it; disabled, either with its glyph in the disabled
    /// ink.
    fn style(&self, theme: &Theme) -> ButtonTheme {
        let ink = self.ink.unwrap_or(theme.colors.accent);
        let look = |fill: RgbaF32, glyph: RgbaF32| WidgetLook {
            chrome: Chrome::rounded(fill, Corners::all(theme.radius.card)),
            text: TextStyleOverrides::NONE.with_color(glyph),
        };
        let rest = look(theme.card.fill, self.idle_glyph.unwrap_or(theme.ink.muted));
        let lit = look(theme.card.lift, self.idle_glyph.unwrap_or(ink));
        let on = look(theme.on_fill(ink, false), ink);
        let on_lit = look(theme.on_fill(ink, true), ink);
        let off = look(theme.card.fill, theme.ink.disabled);
        let on_off = look(theme.on_fill(ink, false), theme.ink.disabled);
        support::flush_button(
            StatefulLook {
                disabled: off,
                ..support::hover_looks(rest, lit)
            },
            StatefulLook {
                disabled: on_off,
                ..support::hover_looks(on, on_lit)
            },
        )
    }
}
