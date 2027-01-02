//! Inline editor for `Binding::Const(ConstValue)` on an input port.
//!
//! Renders next to the port label and gives the action its host makes of the constant a person
//! changed it to: an edit of a node's input or of an interface's default.
//!
//! Supports `Int`, `Float`, `Bool`, `String`, and a path (a pick button summarizing the chosen path
//! or paths). `Enum` and `Custom` render as a dropdown over the type's variants. `Any` renders as a
//! text field that infers the literal's kind and keeps a path or an enum's value one (see
//! [`parse_any`]). `Int` and `Float` are an editable
//! `DragValue`: drag to scrub, click to type.
//!
//! Every editor emits **once per committed gesture**, not per frame (drag release, Enter or blur),
//! so one scrub or typed entry lands as one `SetInput` undo step.

use std::fmt::{self as std_fmt, Display, Formatter};
use std::sync::Arc;

use common::Libm;
use palantir::{
    Align, Button, Checkbox, ComboBox, Configure, DragValue, Edit, Numeric, Panel, Response,
    Sizing, Text, TextEdit, TextEvent, TextInput, TextWrap, VAlign, WidgetId, fmt,
};
use scenarium::{ConstValue, DataType, FloatSpan, IntSpan, Library, PathForm, ValueDomain};

use crate::core::edit::const_target::ConstTarget;
use crate::gui::format::path_preview::PathPreview;
use crate::gui::format::shown_value::{ShownValue, UNSET, float_decimals};
use crate::gui::frame::app_command::{AppCommand, PathPick};
use crate::gui::path_type::PathType;
use crate::gui::theme::const_editor_theme::ConstEditorTheme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

/// Why a constant reads as its input's type: the load and the edit gate admit no other.
const ADMITTED: &str = "a constant on an input is one its type takes";

/// One const editor: the field it records as and the literal it edits on a port of `data_type`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConstEditor<'a> {
    pub(crate) field: ConstField<'a>,
    pub(crate) library: &'a Library,
    pub(crate) value: &'a ConstValue,
    pub(crate) data_type: DataType,
    /// A span bounds a number's field and shows how far along it the value sits.
    pub(crate) domain: &'a ValueDomain,
    /// Which constant it is.
    pub(crate) target: ConstTarget,
}

/// Where one editor records: its stable id and the theme its visual axes come off.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConstField<'a> {
    pub(crate) theme: &'a ConstEditorTheme,
    /// Stable across frames, so the `TextEdit` / buffer state survives.
    pub(crate) wid: WidgetId,
}

impl ConstEditor<'_> {
    /// Renders the editor, whose commit sets the constant [`Self::target`].
    pub(crate) fn show(self, ui: &mut Ui) {
        let ConstEditor {
            field,
            library,
            value,
            data_type,
            domain,
            target,
        } = self;
        // A type the library does not register (kept as written by a compound's interface) has no
        // editor; its constant shows as written.
        if !library.knows(data_type) {
            field.read_only(ui, ShownValue(value));
            return;
        }
        // The widget follows the declared port type, not the stored literal's kind: the next commit
        // stores the declared kind.
        match data_type {
            // Several paths are no one line of text.
            DataType::Any if matches!(value, ConstValue::FsPaths(_)) => {
                field.read_only(ui, ShownValue(value));
            }
            DataType::Any => {
                let shown = fmt!(ui, "{}", AnyText(value));
                let kind = TextKind::of(value);
                field
                    .text(ui, shown)
                    .on_commit(ui, move |text| UiAction::SetConst {
                        target,
                        value: parse_any(text, kind),
                    });
            }
            DataType::Int => {
                let cur = value.as_i64().expect(ADMITTED);
                let span = match domain {
                    ValueDomain::Int(span) => Some(*span),
                    _ => None,
                };
                field
                    .int(ui, cur, span)
                    .on_commit(ui, move |int| UiAction::SetConst {
                        target,
                        value: ConstValue::Int(int),
                    });
            }
            DataType::Float => {
                let cur = value.as_f64().expect(ADMITTED);
                let span = match domain {
                    ValueDomain::Float(span) => Some(*span),
                    _ => None,
                };
                field
                    .float(ui, cur, span)
                    .on_commit(ui, move |float| UiAction::SetConst {
                        target,
                        value: ConstValue::Float(float),
                    });
            }
            DataType::Bool => {
                let cur = value.as_bool().expect(ADMITTED);
                Checkbox::new(cur)
                    .id(field.wid)
                    .show(ui)
                    .on_change(ui, move |on| UiAction::SetConst {
                        target,
                        value: ConstValue::Bool(on),
                    });
            }
            DataType::String => {
                let cur = value.as_string().expect(ADMITTED);
                field
                    .text(ui, cur)
                    .on_commit(ui, move |text| UiAction::SetConst {
                        target,
                        value: ConstValue::String(text),
                    });
            }
            DataType::Dir | DataType::File { .. } => {
                let path_type = PathType::of(data_type).expect("a directory or a file is a path");
                let preview = match value {
                    ConstValue::FsPaths(paths) => PathPreview::multi(paths),
                    path => PathPreview::single(path.as_fs_path().expect(ADMITTED)),
                };
                let label: TextInput<'_> = match &preview {
                    Some(preview) => fmt!(ui, "{preview}").into(),
                    None => path_type.prompt().into(),
                };
                // A file name cut in the middle keeps its extension, which tells one model or
                // frame from the next; the whole path is the tooltip.
                let tooltip = match (&preview, value) {
                    (Some(PathPreview::Name(_)), ConstValue::FsPath(path)) => Some(path.as_str()),
                    _ => None,
                };
                let button = Button::new(label)
                    .id(field.wid)
                    .style(&field.theme.button)
                    .text_wrap(TextWrap::EllipsisMiddle)
                    .text_align(Align::LEFT)
                    .size(Sizing::FILL)
                    .min_width(field.theme.width)
                    .show(ui);
                support::tooltip_after(ui, &button, tooltip);
                button.on_click(ui, move |_| {
                    UiAction::App(AppCommand::PickPath(PathPick { target, path_type }))
                });
            }
            // The names live on the library's type, not on the value or the id-only `DataType`. A
            // custom type's are what a pick-or-wire input takes in place of a wire.
            DataType::Enum(_) | DataType::Custom(_) => {
                let variants = library.variants(data_type).expect(ADMITTED);
                let named = |name: &str| {
                    let mut variants = variants.iter();
                    let variant = variants.find(|variant| *variant.name == *name);
                    variant.expect(ADMITTED)
                };
                let cur = &named(value.as_enum().expect(ADMITTED)).name;
                let options = variants.iter().map(|variant| Arc::clone(&variant.name));
                ComboBox::new(cur, options, |name| named(name).label.as_str())
                    .id(field.wid)
                    .button_style(&field.theme.button)
                    .size(Sizing::FILL)
                    .min_width(field.theme.width)
                    .show(ui)
                    .on_change(ui, move |name| UiAction::SetConst {
                        target,
                        value: ConstValue::Enum(name.to_string()),
                    });
            }
        }
    }
}

impl<'a> ConstField<'a> {
    /// A constant no editor takes, shown as written.
    fn read_only(self, ui: &mut Ui, shown: ShownValue<'_>) {
        let text = fmt!(ui, "{shown}");
        self.resting(ui, text);
    }

    /// An input with nothing in it: [`UNSET`].
    pub(crate) fn empty(self, ui: &mut Ui) {
        self.resting(ui, UNSET);
    }

    /// `text` in the muted ink, in a box with an editor's resting look. It senses nothing, so a
    /// click falls through to the row.
    fn resting<'t>(self, ui: &mut Ui, text: impl Into<TextInput<'t>>) {
        let Self { theme, wid } = self;
        let editor = &theme.field;
        Panel::hstack()
            .id(wid)
            .size(Sizing::FILL)
            .min_width(theme.width)
            .padding(editor.defaults.padding)
            .child_align(VAlign::Center)
            .chrome(editor.looks.normal.chrome.clone())
            .show(ui, |ui| {
                Text::new(text)
                    .color(theme.unset)
                    .text_wrap(TextWrap::EllipsisMiddle)
                    .show(ui);
            });
    }

    /// A text field over `cur`.
    fn text<'t>(self, ui: &mut Ui, cur: impl Into<TextInput<'t>>) -> Response<TextEvent> {
        let Self { theme, wid } = self;
        TextEdit::new(cur)
            .id(wid)
            .style(&theme.field)
            .size(Sizing::FILL)
            .min_width(theme.width)
            .show(ui)
    }

    /// Editor for an `Int` const. A span with both ends shows the value's place as palantir's range
    /// fill.
    fn int(self, ui: &mut Ui, cur: i64, span: Option<IntSpan>) -> Response<Edit<i64>> {
        let mut value = self.number(DragValue::new(cur)).speed(int_speed(cur));
        if let Some(span) = span {
            value = value.range(int_end(span.min())..=span.max().map_or(f64::INFINITY, int_end));
        }
        value.show(ui)
    }

    /// `Float` sibling of [`Self::int`].
    fn float(self, ui: &mut Ui, cur: f64, span: Option<FloatSpan>) -> Response<Edit<f64>> {
        let mut value = self
            .number(DragValue::new(cur))
            .speed(float_speed(cur, span))
            .decimals(float_decimals(cur));
        if let Some(span) = span {
            value = value.range(span.min()..=span.max().unwrap_or(f64::INFINITY));
        }
        value.show(ui)
    }

    fn number<T: Numeric>(self, value: DragValue<'a, T>) -> DragValue<'a, T> {
        let Self { theme, wid } = self;
        value
            .style(&theme.number)
            .text_align(Align::LEFT)
            .range_fill(true)
            .size(Sizing::FILL)
            .min_width(theme.width)
            .id(wid)
    }
}

/// An integer span's end as the `f64` a field's range reads. An end past ±2^53 rounds to the
/// nearest float, where a field's figures could not show the difference anyway.
#[expect(
    clippy::cast_precision_loss,
    reason = "an end past 2^53 rounds, below what a field shows"
)]
const fn int_end(end: i64) -> f64 {
    end as f64
}

/// Canonical text for an `Any` const so [`parse_any`] round-trips numeric and bool kinds: `Float`
/// keeps its `.0` (else `3.0` reparses as `Int`). A numeric-looking `String` is the one kind that
/// doesn't round-trip, an accepted ambiguity.
#[derive(Clone, Copy, Debug)]
struct AnyText<'a>(&'a ConstValue);

impl Display for AnyText<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std_fmt::Result {
        match self.0 {
            ConstValue::Float(value) => write!(f, "{value:?}"),
            other => write!(f, "{other}"),
        }
    }
}

/// What the text of an `Any` const says beside itself, as no text tells a path or an enum's value
/// from a string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextKind {
    Path,
    Enum,
    Inferred,
}

impl TextKind {
    const fn of(value: &ConstValue) -> Self {
        match value {
            ConstValue::FsPath(_) | ConstValue::FsPaths(_) => Self::Path,
            ConstValue::Enum(_) => Self::Enum,
            ConstValue::Float(_)
            | ConstValue::Int(_)
            | ConstValue::Bool(_)
            | ConstValue::String(_) => Self::Inferred,
        }
    }
}

/// The constant `text` is, typed over one of `kind`. A path and an enum's value stay what they
/// were; a path no longer, once the text is relative, which no folder is known to complete. Else
/// the tightest kind the text reads as: `true`/`false` (any casing) → `Bool`, an `i64` → `Int`, a
/// *finite* `f64` → `Float` (so `"nan"`/`"inf"` stay text), else `String`, tried in that order.
fn parse_any(text: String, kind: TextKind) -> ConstValue {
    match kind {
        TextKind::Path if PathForm::of(&text) != PathForm::Relative => {
            return ConstValue::FsPath(text);
        }
        TextKind::Enum => return ConstValue::Enum(text),
        TextKind::Path | TextKind::Inferred => {}
    }
    if text.eq_ignore_ascii_case("true") {
        return ConstValue::Bool(true);
    }
    if text.eq_ignore_ascii_case("false") {
        return ConstValue::Bool(false);
    }
    if let Ok(int) = text.parse::<i64>() {
        return ConstValue::Int(int);
    }
    if let Ok(float) = text.parse::<f64>()
        && float.is_finite()
    {
        return ConstValue::Float(float);
    }
    ConstValue::String(text)
}

/// Drag speed for a float: 1 % of the value's magnitude per logical pixel, and at least 1 % of a
/// finite `span`, else a unit of the value's last shown decimal. Sampled by `DragValue` at drag
/// start, so it stays fixed for the duration of a drag.
fn float_speed(v: f64, span: Option<FloatSpan>) -> f64 {
    let across = span
        .and_then(|span| Some(span.max()? * 0.01 - span.min() * 0.01))
        // A span a few subnormals wide.
        .filter(|&across| across > 0.0);
    let floor = across.unwrap_or_else(|| {
        let decimals = i32::try_from(float_decimals(v)).expect("at most 15");
        1.0 / 10_f64.libm_powi(decimals)
    });
    (v.abs() * 0.01).max(floor)
}

/// Drag speed for an integer: same magnitude-relative scaling, floored at
/// `0.25`/px so small counts stay adjustable (~4 px per step near zero).
fn int_speed(v: i64) -> f64 {
    ((v.unsigned_abs() as f64) * 0.01).max(0.25)
}

#[cfg(test)]
mod tests;
