//! Shared record-time scraps used across the GUI tree: the width of a
//! figure, a dot and layout spacers. A toolbar's pill lives in [`pill`](crate::gui::widgets::pill),
//! its chips in [`chip`](crate::gui::widgets::chip).

use palantir::widget::Recorder;
use palantir::{
    AnimationSpec, Block, Brush, ButtonTheme, Chrome, CircleShape, Configure, FontFamily, Rect,
    Response, RgbaF32, Shape, Size, Sizing, SlotDefaults, Spacing, StatefulLook, TextInput,
    TextRun, TextStyle, TextStyleOverrides, Tooltip, WidgetLook,
};

use glam::Vec2;

use crate::gui::theme::Theme;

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
pub(crate) fn dot_cell(ui: &mut Recorder, theme: &Theme, hue: RgbaF32) {
    let side = theme.icon.dot;
    Block::new()
        .size(side)
        .chrome(Chrome::rounded(hue, side * 0.5))
        .show(ui);
}

/// An empty stretch panel pushing the following hstack siblings to the far edge.
pub(crate) fn hspacer(ui: &mut Recorder) {
    Block::new().width(Sizing::FILL).show(ui);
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

/// A look of `fill` under `ink`, its corners at `radius`; a `None` fill paints no quad.
pub(crate) fn look(fill: Option<RgbaF32>, ink: RgbaF32, radius: f32) -> WidgetLook {
    WidgetLook {
        chrome: Chrome::rounded(fill.map_or(Brush::TRANSPARENT, Brush::from), radius),
        text: TextStyleOverrides::NONE.with_color(ink),
    }
}

/// The looks of a bare control that can be on, a toolbar's chip or a header's button: off, no fill
/// under the muted ink, and the hover lift under `ink` under the pointer; on, a wash of `ink` over
/// the card's fill under `ink`, a step stronger under the pointer; disabled, either in the disabled
/// ink. A wash, not a solid swatch, since a setting is passive and solid fills belong to live
/// status.
pub(crate) fn toggle_looks(theme: &Theme, ink: RgbaF32, radius: f32) -> ButtonTheme {
    let look = |fill, ink| look(fill, ink, radius);
    let disabled = theme.ink.disabled;
    let on = Some(theme.on_fill(ink, false));
    let on_lit = Some(theme.on_fill(ink, true));
    flush_button(
        StatefulLook {
            disabled: look(None, disabled),
            ..hover_looks(
                look(None, theme.ink.muted),
                look(Some(theme.card.lift), ink),
            )
        },
        StatefulLook {
            disabled: look(on, disabled),
            ..hover_looks(look(on, ink), look(on_lit, ink))
        },
    )
}

/// A button that draws its own box: `unselected` while off, `selected` while on, no padding or
/// margin, and no transition, as darkroom's controls snap.
pub(crate) const fn flush_button(unselected: StatefulLook, selected: StatefulLook) -> ButtonTheme {
    ButtonTheme {
        unselected,
        selected,
        gap: 0.0,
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
