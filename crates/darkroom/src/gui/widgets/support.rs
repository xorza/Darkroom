//! Shared record-time scraps used across the GUI tree: text styles derived from the theme base,
//! a dot and layout spacers. A toolbar's pill lives in [`pill`](crate::gui::widgets::pill), its
//! chips in [`chip`](crate::gui::widgets::chip).

use palantir::Window;
use palantir::widget::Recorder;
use palantir::{
    AnimationSpec, Block, Brush, ButtonTheme, Chrome, CircleShape, Configure, FontFamily,
    FontWeight, Rect, Response, RgbaF32, Shape, Size, SizeSpec, SlotDefaults, Spacing,
    StatefulLook, TextInput, TextRun, TextStyle, TextStyleOverrides, Tooltip, WidgetLook,
};

use glam::Vec2;

use crate::gui::theme::Theme;

pub(crate) fn sized_text(ui: &Window, px: f32) -> TextStyle {
    TextStyle {
        font_size: px,
        ..ui.theme().text
    }
}

/// [`sized_text`] in an explicit ink.
pub(crate) fn colored_text(ui: &Window, color: RgbaF32, px: f32) -> TextStyle {
    TextStyle {
        color,
        ..sized_text(ui, px)
    }
}

/// [`colored_text`] in the shared de-emphasized ink, the common readout/label style.
pub(crate) fn muted_text(ui: &Window, theme: &Theme, px: f32) -> TextStyle {
    colored_text(ui, theme.ink.muted, px)
}

pub(crate) fn body_text(ui: &Window, theme: &Theme) -> TextStyle {
    sized_text(ui, theme.font.body)
}

/// The title tier in bold: a node's name in the inspector, a dialog's title. The canvas draws a
/// node's name bold too, at the body tier its row has room for.
pub(crate) fn title_text(ui: &Window, theme: &Theme) -> TextStyle {
    TextStyle {
        weight: FontWeight::BOLD,
        ..sized_text(ui, theme.font.title)
    }
}

/// A heading over a section of a pane: the body tier, semibold.
pub(crate) fn heading_text(ui: &Window, theme: &Theme) -> TextStyle {
    TextStyle {
        weight: FontWeight::SEMI_BOLD,
        ..body_text(ui, theme)
    }
}

/// A caption over a group: the caption tier, semibold, in the muted ink — a column's of the
/// interface table, a preferences section's, a palette category's.
pub(crate) fn caption_text(ui: &Window, theme: &Theme) -> TextStyle {
    TextStyle {
        weight: FontWeight::SEMI_BOLD,
        ..muted_text(ui, theme, theme.font.caption)
    }
}

/// A figure: the caption tier in the monospace family, so digits hold their column.
pub(crate) fn figure_text(ui: &Window, theme: &Theme) -> TextStyle {
    mono_text(ui, theme.font.caption)
}

/// [`sized_text`] in the monospace family, for tabular readouts that should hold a column.
pub(crate) fn mono_text(ui: &Window, px: f32) -> TextStyle {
    TextStyle {
        family: FontFamily::MONO,
        ..sized_text(ui, px)
    }
}

/// The width `glyphs` figures take in `style`, as palantir measures them: the floor of a readout
/// that changes while it is watched, so the line beside it holds still as its digit count
/// changes. Measured on zeros, as every figure of the mono face advances alike.
pub(crate) fn figure_width(ui: &mut Recorder, style: &TextStyle, glyphs: u8) -> f32 {
    /// Two counts of 20 digits, the most a `usize` takes, and the ` / ` between them.
    const FIGURES: &str = "0000000000000000000000000000000000000000000";
    let text = &FIGURES[..usize::from(glyphs)];
    ui.probe_text(TextRun::new(text, style.font())).size().w
}

pub(crate) const fn dot(center: Vec2, r: f32) -> CircleShape {
    Shape::circle().at(Rect::from_center_size(center, Size::new(2.0 * r, 2.0 * r)))
}

/// A filled circle of the theme's `icon.dot` side that takes its side in layout, so a label flows
/// after it: the unsaved mark, a memory pool's key. [`dot`] is the bare shape, with no layout.
pub(crate) fn dot_cell(ui: &mut Recorder, salt: &'static str, theme: &Theme, hue: RgbaF32) {
    let side = theme.icon.dot;
    Block::new()
        .id_salt(salt)
        .size(side)
        .chrome(Chrome::rounded(hue, side * 0.5))
        .show(ui);
}

/// An empty stretch panel pushing the following hstack siblings to the far edge; `salt` keeps
/// sibling spacers' ids distinct.
pub(crate) fn hspacer(ui: &mut Recorder, salt: &'static str) {
    Block::new().id_salt(salt).size(SizeSpec::FILL_W).show(ui);
}

/// `rest` at rest and while disabled, `lit` under the pointer and while pressed: a press looks as
/// the pointer over it does.
pub(crate) fn hover_looks(rest: WidgetLook, lit: WidgetLook) -> StatefulLook {
    StatefulLook {
        normal: rest.clone(),
        hovered: lit.clone(),
        active: lit,
        disabled: rest,
    }
}

/// A button that draws its own box: `unselected` while off, `selected` while on, no padding or
/// margin, and no transition, as darkroom's controls snap.
pub(crate) const fn flush_button(unselected: StatefulLook, selected: StatefulLook) -> ButtonTheme {
    ButtonTheme {
        unselected,
        selected,
        defaults: SlotDefaults {
            padding: Spacing::ZERO,
            margin: Spacing::ZERO,
            transition: AnimationSpec::SNAP,
            press: None,
        },
    }
}

/// A readout on a floating bar that opens a menu: a label in the monospace family, bare at rest and
/// lifted as a chip under the pointer.
pub(crate) fn readout_button(theme: &Theme) -> ButtonTheme {
    let look = |fill: Brush| WidgetLook {
        chrome: Chrome::rounded(fill, theme.radius.card),
        text: TextStyleOverrides::NONE
            .with_family(FontFamily::MONO)
            .with_color(theme.ink.text),
    };
    let looks = hover_looks(look(Brush::TRANSPARENT), look(theme.card.lift.into()));
    flush_button(looks.clone(), looks)
}

/// Shows `tooltip` as a hover tooltip anchored to the widget whose response is `trigger`; `None`
/// records none. `Option` rather than an empty-string sentinel: "no tooltip" differs from "a blank
/// tooltip". A `&'static str` stays borrowed until the bubble records, and a
/// [`fmt!`](palantir::fmt) one is already in the pass's arena.
pub(crate) fn tooltip_after<'a, E>(
    ui: &mut Recorder,
    trigger: &'a Response<E>,
    tooltip: Option<impl Into<TextInput<'a>>>,
) {
    if let Some(tooltip) = tooltip {
        Tooltip::on(trigger, tooltip).show(ui);
    }
}
