//! The glass bar a floating toolbar's [`Chip`](crate::gui::widgets::chip::Chip)s ride on, over the
//! graph canvas and over the image viewer's picture.

use palantir::widget::Recorder;
use palantir::{Block, Chrome, Configure, Layers, Panel, Sense, Shape, Ui, VAlign};

use crate::gui::theme::Theme;

/// One floating bar: `place`, a stack that carries its id and where it sits, dressed in the bar's
/// glass, and on it the row `body` records. The bar senses pointer gestures itself, so a drag or a
/// scroll starting between chips stays on it instead of falling through to the canvas or image
/// beneath.
pub(crate) fn show<A: 'static>(
    ui: &mut Ui<A>,
    theme: &Theme,
    place: Panel<Layers>,
    body: impl FnOnce(&mut Ui<A>),
) {
    place
        .sense(Sense::CLICK | Sense::DRAG | Sense::SCROLL)
        .show(ui, |ui| {
            glass(ui, theme);
            Panel::hstack()
                .child_align(VAlign::Center)
                .gap(theme.space.xs)
                .padding(theme.space.xs)
                .show(ui, body);
        });
}

/// The bar's glass over the whole of the stack being recorded, under what it records next.
pub(crate) fn glass(ui: &mut Recorder, theme: &Theme) {
    let bar = &theme.bar;
    let shape = Shape::rect().corners(bar.panel.corners);
    let paint = bar.panel.paint.clone();
    match &bar.material {
        Some(material) => ui.add_shape(shape, paint.with_material(material.clone())),
        None => ui.add_shape(shape, paint),
    };
}

/// A row bar's height: a toolbar chip and the bar's padding above and below it, which a readout
/// beside it takes so the two line up.
pub(crate) fn height(theme: &Theme) -> f32 {
    theme.icon.toolbar.side() + 2.0 * theme.space.xs
}

/// A thin upright rule between groups of controls that share one bar.
pub(crate) fn rule(ui: &mut Recorder, theme: &Theme) {
    Block::new()
        .size((theme.stroke.line, theme.icon.toolbar.icon))
        .margin((theme.space.xs, 0.0))
        .chrome(Chrome::new(theme.on_fill(theme.ink.text, true)))
        .show(ui);
}
