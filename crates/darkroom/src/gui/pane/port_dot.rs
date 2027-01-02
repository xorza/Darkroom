//! [`PortDot`]: a port's dot in a list of ports at the interface's size.

use palantir::{Block, Border, Chrome, Configure, Corners, RgbaF32, WidgetId};
use scenarium::DataType;

use crate::core::edit::port_edit::InterfaceSide;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::theme::Theme;
use crate::gui::ui_action::Ui;

/// A port's dot as the node paints it: a disc in its type's hue, a ring for an input that takes
/// any type, or a blank for an input that takes only a constant, which the node draws no port
/// for; the blank keeps the names in one column.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PortDot {
    color: RgbaF32,
    fill: DotFill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DotFill {
    Disc,
    Ring,
    Blank,
}

impl PortDot {
    pub(crate) const BLANK: Self = Self {
        color: RgbaF32::TRANSPARENT,
        fill: DotFill::Blank,
    };

    pub(crate) fn of(graph_ctx: GraphCtx<'_>, side: InterfaceSide, data_type: DataType) -> Self {
        Self {
            color: graph_ctx.port_color(data_type),
            fill: if side == InterfaceSide::Inputs && data_type == DataType::Any {
                DotFill::Ring
            } else {
                DotFill::Disc
            },
        }
    }

    pub(crate) fn show(self, ui: &mut Ui, theme: &Theme, wid: WidgetId) {
        let side = theme.port.row_dot;
        let corners = Corners::all(side * 0.5);
        let chrome = match self.fill {
            DotFill::Disc => Chrome::rounded(self.color, corners),
            DotFill::Ring => Chrome::rounded(RgbaF32::TRANSPARENT, corners)
                .with_border(Border::new(self.color, theme.stroke.line)),
            DotFill::Blank => Chrome::NONE,
        };
        Block::new().id(wid).size(side).chrome(chrome).show(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A port's dot wears its type's hue, an input that takes any type is a ring in the untyped
    /// port's ink, an output of any type a disc in it, and so is a type the library does not
    /// register.
    #[test]
    fn a_port_dot_wears_its_type_hue() {
        use scenarium::CustomTypeId;

        use crate::gui::graph_ctx::test_internals::GraphCtxFixture;

        let fixture = GraphCtxFixture::default();
        let (ctx, theme) = (fixture.graph_ctx(), &fixture.theme);
        let of = |data_type| PortDot::of(ctx, InterfaceSide::Inputs, data_type);
        let float = of(DataType::Float);
        assert_eq!(
            (float.color, float.fill),
            (theme.type_colors.float, DotFill::Disc)
        );
        let any = of(DataType::Any);
        assert_eq!((any.color, any.fill), (theme.port.input, DotFill::Ring));
        let output = PortDot::of(ctx, InterfaceSide::Outputs, DataType::Any);
        assert_eq!(
            (output.color, output.fill),
            (theme.port.input, DotFill::Disc)
        );
        assert_ne!(float.color, any.color);
        let unknown = DataType::Custom(CustomTypeId::from_u128(77));
        assert_ne!(
            theme.port_color(unknown),
            theme.port.input,
            "premise: it has a hue"
        );
        let unknown = of(unknown);
        assert_eq!(
            (unknown.color, unknown.fill),
            (theme.port.input, DotFill::Disc)
        );
    }
}
