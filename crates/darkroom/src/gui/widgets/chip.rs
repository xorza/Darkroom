//! [`Chip`]: the square glyph button a toolbar pill carries.

use palantir::widget::Recorder;
use palantir::{
    Brush, Button, ButtonTheme, Chrome, Configure, Rect, Response, RgbaF32, Shortcut, Sizing,
    Spacing, StatefulLook, TextInput, TextStyleOverrides, TextWrap, WidgetId, WidgetLook, fmt,
};

use crate::gui::command::Command;
use crate::gui::theme::Theme;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::support;

/// One square chip button riding a floating bar: a bare rounded chip whose icon is painted by a
/// caller closure in the ink the chip's state resolves, with a hover tooltip. Momentary by default:
/// no fill, which lifts on hover, and a muted glyph that lights in the chip's ink under the pointer.
/// [`selected`](Self::selected) shows its on state, as an [`IconButton`]'s does. Builder chain
/// ending in [`show`](Self::show), like a palantir widget. One with a [`word`](Self::word) is as
/// wide as its icon and the word take.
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
    word: Option<&'static str>,
}

/// Whether a bar has the room for its chips' words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChipFace {
    Icon,
    /// The icon, then a word that says it.
    IconAndWord,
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
            word: None,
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
            word: None,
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

    /// Glyph ink while off, whatever its word's. Default: the muted ink, lighting in the chip's ink under the pointer.
    pub(crate) const fn idle_glyph(mut self, color: RgbaF32) -> Self {
        self.idle_glyph = Some(color);
        self
    }

    /// The chip's ink: its glyph while on or under the pointer, and the wash behind it while on.
    /// Default: the text ink.
    pub(crate) const fn ink(mut self, color: RgbaF32) -> Self {
        self.ink = Some(color);
        self
    }

    /// Say the chip in `word` beside its icon, where `face` has the room.
    pub(crate) const fn word(mut self, face: ChipFace, word: &'static str) -> Self {
        self.word = match face {
            ChipFace::Icon => None,
            ChipFace::IconAndWord => Some(word),
        };
        self
    }

    pub(crate) fn show_icon(self, ui: &mut Recorder, theme: &Theme, icon: Icon) -> Response {
        let toolbar = theme.icon.toolbar;
        self.show(ui, theme, |ui, _, color| {
            let (inset, side) = (toolbar.inset, toolbar.icon);
            icon.draw(ui, Rect::new(inset, inset, side, side), color);
        })
    }

    pub(crate) fn show(
        self,
        ui: &mut Recorder,
        theme: &Theme,
        draw_glyph: impl FnOnce(&mut Recorder, f32, RgbaF32),
    ) -> Response {
        let s = theme.icon.toolbar.side();
        let style = self.style(theme);
        let idle = self.idle_glyph.filter(|_| !self.selected && !self.disabled);
        let button = match self.word {
            None => Button::new().size(s),
            // The icon's square, then the word, which starts at the square's inner edge.
            Some(word) => Button::new()
                .label(word)
                .text_wrap(TextWrap::SingleLine)
                .padding(Spacing::new(s, 0.0, theme.space.md, 0.0))
                .size((Sizing::HUG, s)),
        }
        .id(self.wid)
        .focusable(false)
        .style(&style)
        .selected(self.selected)
        .disabled(self.disabled)
        .show_with(ui, |ui, text| draw_glyph(ui, s, idle.unwrap_or(text.color)));
        let tooltip: TextInput<'_> = match self.shortcut {
            Some(shortcut) => fmt!(ui, "{} \u{b7} {shortcut}", self.tooltip).into(),
            None => self.tooltip.into(),
        };
        support::tooltip_after(ui, &button.response, Some(tooltip));
        button.response
    }

    /// The chip's looks: off, no fill, lifting under the pointer under the idle glyph; on, the wash of
    /// its ink under a glyph in it; disabled, either with its glyph in the disabled ink.
    fn style(&self, theme: &Theme) -> ButtonTheme {
        let ink = self.ink.unwrap_or(theme.ink.text);
        let look = |fill: Option<RgbaF32>, glyph: RgbaF32| WidgetLook {
            chrome: Chrome::rounded(
                fill.map_or(Brush::TRANSPARENT, Brush::from),
                theme.radius.card,
            ),
            text: TextStyleOverrides::NONE.with_color(glyph),
        };
        let rest = look(None, theme.ink.muted);
        let lit = look(Some(theme.card.lift), ink);
        let on = look(Some(theme.on_fill(ink, false)), ink);
        let on_lit = look(Some(theme.on_fill(ink, true)), ink);
        let off = look(None, theme.ink.disabled);
        let on_off = look(Some(theme.on_fill(ink, false)), theme.ink.disabled);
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
