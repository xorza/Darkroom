//! [`ConstEditorTheme`]: how an inline const editor is styled.

use palantir::widget::{Lerp, ThemeSlots};
use palantir::{ButtonTheme, DragValueTheme, FontFamily, RgbaF32, TextEditTheme, WidgetsTheme};

use crate::gui::theme::color;
use crate::gui::theme::tint_scale::TintScale;

const VALUE_EDITOR_WIDTH: f32 = 100.0;
/// Upper bound on the value column: a longer value ellipsizes instead of stretching the node.
const VALUE_EDITOR_MAX_WIDTH: f32 = 240.0;

/// Per-widget theme bundle for the inline const editor on a `Binding::Const` input port: the
/// `Button`/`ComboBox` look the path pick, enum and presets wear, the `DragValue` look of a number
/// in the same box, the text field a string types into, and the bounds of the value column.
///
/// A value reads as a field at rest, as Blender's and Unreal's node inputs do: its chip wears a
/// quiet box of its own.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct ConstEditorTheme {
    /// The chip a path pick, an enum and a preset show.
    pub(crate) button: ButtonTheme,
    /// The text field a string, and a value of no declared kind, type into: [`Self::number`]'s
    /// editor in the proportional face.
    pub(crate) field: TextEditTheme,
    /// The chip a number scrubs on, and its editor, with the figures in the mono face, which
    /// then line up from row to row.
    pub(crate) number: DragValueTheme,
    /// The ink an empty input's "—" reads in: an optional one left unset, or one bound to
    /// nothing that could hold a constant.
    pub(crate) unset: RgbaF32,
    /// Minimum logical-px width of the value column.
    pub(crate) width: f32,
    /// Maximum logical-px width of the value column.
    pub(crate) max_width: f32,
}

impl ConstEditorTheme {
    /// The box is palantir's `subtle` button over `p` and `m` (no border), inset as `widgets`' text
    /// field, on the surround: a well in the node's lighter body in the dark scheme, a gray field on
    /// the white card in the light one. The pointer over it and a press wash the text ink over it.
    /// Number and field take the caret and placeholder of `widgets`' text field and the selection
    /// of its drag value; the range fill is neutral, as the accent marks a selection alone.
    pub(super) fn new(
        p: &palantir::Palette,
        m: &palantir::Metrics,
        widgets: &WidgetsTheme,
        tint: &TintScale,
    ) -> Self {
        let field = &widgets.text_edit;
        let mut button = ButtonTheme::subtle(p, m);
        button.defaults.padding = field.defaults.padding;
        let washed = |strength| color::wash(p.text, strength, p.surround);
        let looks = &mut button.unselected;
        for (look, fill) in [
            (&mut looks.normal, p.surround),
            (&mut looks.hovered, washed(tint.faint)),
            (&mut looks.active, washed(tint.soft)),
            (&mut looks.disabled, p.surround),
        ] {
            look.chrome.paint.fill = fill.into();
        }
        let proportional = DragValueTheme {
            looks: button.unselected.clone(),
            defaults: button.defaults,
            caret: field.caret,
            caret_width: field.caret_width,
            selection: widgets.drag_value.selection,
            range_fill: neutral_layer(p.text, tint.soft, p.surround),
            range_fill_disabled: neutral_layer(p.text, tint.faint, p.surround),
        };
        let mut number = proportional.clone();
        for look in number.looks.each_mut() {
            look.text = look.text.with_family(FontFamily::MONO);
        }
        Self {
            button,
            field: TextEditTheme {
                placeholder: field.placeholder,
                ..proportional.editor()
            },
            number,
            unset: p.text_muted,
            width: VALUE_EDITOR_WIDTH,
            max_width: VALUE_EDITOR_MAX_WIDTH,
        }
    }
}

/// The translucent layer of the gray `ink` that lands on the gray `ground` where
/// [`color::wash`] at `strength` would: a fill drawn over a box whose own fill the pointer changes.
fn neutral_layer(ink: RgbaF32, strength: f32, ground: RgbaF32) -> RgbaF32 {
    let washed = color::wash(ink, strength, ground);
    ink.with_alpha((washed.r - ground.r) / (ink.r - ground.r))
}
