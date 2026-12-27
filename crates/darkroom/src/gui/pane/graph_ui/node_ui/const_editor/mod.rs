//! Inline editor for `Binding::Const(ConstValue)` on an input port.
//!
//! Renders next to the port label and returns a [`ConstEdit`] when the user changes it, which the
//! host turns into an edit of the constant it shows: a node's input or an interface's default.
//!
//! Supports `Int`, `Float`, `Bool`, `String`, and a path (a pick button summarizing the chosen path
//! or paths). `Enum` and `Custom` render as a dropdown over the type's variants. `Any` renders as a
//! text field that infers the literal's kind (see [`parse_any`]). `Int` and `Float` are an editable
//! `DragValue`: drag to scrub, click to type.
//!
//! Every editor emits **once per committed gesture**, not per frame (drag release, Enter or blur),
//! so one scrub or typed entry lands as one `SetInput` undo step. The text fields are palantir's
//! buffered `TextEdit`s, which keep the draft under the editor id, take the document value only
//! while idle and hand the draft over on commit, since a round-trip through number formatting would
//! clobber partial input (typing "3." would reformat to "3").

use std::fmt::{self as std_fmt, Display, Formatter};

use crate::gui::ui_action::Ui;
use common::Libm;
use palantir::{
    Align, Button, Checkbox, ComboBox, Configure, DragValue, Panel, SizeSpec, Text, TextEdit,
    TextInput, TextWrap, VAlign, WidgetId, fmt,
};
use scenarium::{ConstValue, DataType, EnumVariant, FloatSpan, IntSpan, Library, ValueDomain};

use crate::gui::format::path_preview::PathPreview;
use crate::gui::format::shown_value::{ShownValue, UNSET, float_decimals};
use crate::gui::path_type::PathType;
use crate::gui::theme::const_editor_theme::ConstEditorTheme;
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
}

/// What an editor asks of its host, which knows whose constant it edits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ConstEdit {
    Set(ConstValue),
    /// The path's pick button was pressed: the dialog blocks, so the shell runs it once the pass is
    /// over.
    PickPath(PathType),
}

/// Where one editor records: its stable id and the theme its visual axes come off.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConstField<'a> {
    pub(crate) theme: &'a ConstEditorTheme,
    /// Stable across frames, so the `TextEdit` / buffer state survives.
    pub(crate) wid: WidgetId,
}

#[derive(Debug)]
struct DropdownOptions<'a, S> {
    options: &'a [S],
    label: fn(&S) -> &str,
    cur: &'a S,
}

/// Hand-written: `derive` would demand `S: Copy`.
impl<S> Clone for DropdownOptions<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S> Copy for DropdownOptions<'_, S> {}

impl ConstEditor<'_> {
    /// Renders the editor; returns what a commit or a click this frame asks for.
    pub(crate) fn show(self, ui: &mut Ui) -> Option<ConstEdit> {
        let ConstEditor {
            field,
            library,
            value,
            data_type,
            domain,
        } = self;
        // A type the library does not register (kept as written by a compound's interface) has no
        // editor; its constant shows as written.
        if !library.knows(data_type) {
            field.read_only(ui, ShownValue(value));
            return None;
        }
        // The widget follows the declared port type, not the stored literal's kind: the next commit
        // stores the declared kind.
        let edited = match data_type {
            // An untyped port infers the literal's kind from the text (see `parse_any`), keyed on
            // the port type so typing "42" then "hello" flips `Int` → `String`.
            DataType::Any => field.any_smart(ui, value),
            DataType::Int => {
                let cur = value.as_i64().expect(ADMITTED);
                let span = match domain {
                    ValueDomain::Int(span) => Some(*span),
                    _ => None,
                };
                field.int(ui, cur, span)
            }
            DataType::Float => {
                let cur = value.as_f64().expect(ADMITTED);
                let span = match domain {
                    ValueDomain::Float(span) => Some(*span),
                    _ => None,
                };
                field.float(ui, cur, span)
            }
            DataType::Bool => {
                let cur = value.as_bool().expect(ADMITTED);
                let mut draft = cur;
                Checkbox::new(&mut draft).id(field.wid).show(ui);
                (draft != cur).then_some(ConstValue::Bool(draft))
            }
            DataType::String => {
                let cur = value.as_string().expect(ADMITTED);
                field.text(ui, cur).map(ConstValue::String)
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
                let button = Button::new()
                    .id(field.wid)
                    .label(label)
                    .style(&field.theme.button)
                    .text_wrap(TextWrap::EllipsisMiddle)
                    .text_align(Align::LEFT)
                    .size(SizeSpec::FILL)
                    .min_size((field.theme.width, 0.0))
                    .show(ui);
                support::tooltip_after(ui, &button, tooltip);
                return button.clicked().then_some(ConstEdit::PickPath(path_type));
            }
            // The names live on the library's type, not on the value or the id-only `DataType`. A
            // custom type's are what a pick-or-wire input takes in place of a wire.
            DataType::Enum(_) | DataType::Custom(_) => {
                let cur = value.as_enum().expect(ADMITTED);
                let variants = library.variants(data_type).expect(ADMITTED);
                let cur = variants
                    .iter()
                    .find(|variant| variant.name == cur)
                    .expect(ADMITTED);
                let picked = field.combo(
                    ui,
                    DropdownOptions {
                        options: variants,
                        label: |variant: &EnumVariant| variant.label.as_str(),
                        cur,
                    },
                )?;
                Some(ConstValue::Enum(picked.name.clone()))
            }
        };
        edited.map(ConstEdit::Set)
    }
}

impl ConstField<'_> {
    /// A dropdown over `pick`'s options, returning the newly picked one, or `None`. Generic over
    /// the row so no `Vec<&str>` of labels is built per frame.
    fn combo<'o, S: PartialEq>(self, ui: &mut Ui, pick: DropdownOptions<'o, S>) -> Option<&'o S> {
        let DropdownOptions {
            options,
            label,
            mut cur,
        } = pick;
        let changed = ComboBox::labeled(&mut cur, options.iter(), |option| label(option))
            .id(self.wid)
            .button_style(&self.theme.button)
            .size(SizeSpec::FILL)
            .min_size((self.theme.width, 0.0))
            .show(ui)
            .changed;
        changed.then_some(cur)
    }

    /// Editor for an untyped (`Any`) port: one text field reinterpreted as the tightest
    /// [`ConstValue`] (see [`parse_any`], [`any_edit`]).
    fn any_smart(self, ui: &mut Ui, value: &ConstValue) -> Option<ConstValue> {
        let shown = fmt!(ui, "{}", AnyText(value));
        any_edit(&self.text(ui, shown)?, value)
    }

    /// A constant of an unregistered type shown as written.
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
            .size(SizeSpec::FILL)
            .min_size((theme.width, 0.0))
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

    /// A buffered `TextEdit` over `cur`: returns the draft on the frame an edit commits with a
    /// change (Enter, or focus left the field), else `None`; Escape puts `cur` back.
    fn text<'t>(self, ui: &mut Ui, cur: impl Into<TextInput<'t>>) -> Option<String> {
        let Self { theme, wid } = self;
        TextEdit::buffered(cur)
            .id(wid)
            .style(&theme.field)
            .size(SizeSpec::FILL)
            .min_size((theme.width, 0.0))
            .show(ui)
            .committed_text
    }

    /// Editor for an `Int` const: an editable `DragValue` whose draft re-seeds from the document
    /// each frame and is emitted only on the `committed` frame, carrying the gesture's final value.
    /// A span with both ends shows the value's place as palantir's range fill.
    fn int(self, ui: &mut Ui, cur: i64, span: Option<IntSpan>) -> Option<ConstValue> {
        let mut draft = cur;
        let mut value = DragValue::new(&mut draft)
            .speed(int_speed(cur))
            .style(&self.theme.number)
            .text_align(Align::LEFT)
            .range_fill(true)
            .size(SizeSpec::FILL)
            .min_size((self.theme.width, 0.0))
            .id(self.wid);
        if let Some(span) = span {
            value = value.range(int_end(span.min())..=span.max().map_or(f64::INFINITY, int_end));
        }
        let committed = value.show(ui).committed;
        (committed && draft != cur).then_some(ConstValue::Int(draft))
    }

    /// `Float` sibling of [`Self::int`].
    fn float(self, ui: &mut Ui, cur: f64, span: Option<FloatSpan>) -> Option<ConstValue> {
        let mut draft = cur;
        let mut value = DragValue::new(&mut draft)
            .speed(float_speed(cur, span))
            .decimals(float_decimals(cur))
            .style(&self.theme.number)
            .text_align(Align::LEFT)
            .range_fill(true)
            .size(SizeSpec::FILL)
            .min_size((self.theme.width, 0.0))
            .id(self.wid);
        if let Some(span) = span {
            value = value.range(span.min()..=span.max().unwrap_or(f64::INFINITY));
        }
        let committed = value.show(ui).committed;
        // Bit-exact, as `ConstValue`'s `PartialEq` is, so `1.0` → `1` (same value, different
        // text) emits no change.
        (committed && draft.to_bits() != cur.to_bits()).then_some(ConstValue::Float(draft))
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

/// What committing `text` in an `Any` field showing `value` sets it to, or `None` when it reads
/// back as `value`. [`AnyText`] and [`parse_any`] don't round-trip every value, as a numeric
/// `String` reads back as a number, so the field hands over only a text that differs from the one it
/// showed.
fn any_edit(text: &str, value: &ConstValue) -> Option<ConstValue> {
    let parsed = parse_any(text);
    (parsed != *value).then_some(parsed)
}

/// Infers the tightest [`ConstValue`] from `text`: `true`/`false` (any casing) → `Bool`, an `i64` →
/// `Int`, a *finite* `f64` → `Float` (so `"nan"`/`"inf"` stay text), else `String`, tried in that
/// order.
fn parse_any(text: &str) -> ConstValue {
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
    ConstValue::String(text.to_owned())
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
