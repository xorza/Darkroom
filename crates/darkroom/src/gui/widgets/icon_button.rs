//! [`IconButton`]: the small bare button and the read-only mark a node's header carries.

use palantir::widget::Recorder;
use palantir::{
    Button, ButtonTheme, Configure, Rect, Response, RgbaF32, Sense, Visibility, WidgetId,
};

use crate::gui::theme::Theme;
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::support;

/// What the button is: a control the user presses, or a mark that only tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Press,
    /// Senses hover alone, for its tooltip, so a click falls through to the node.
    Mark,
}

/// One icon in the control icon box, or [in a line of text](Self::inline), with a tooltip.
/// A control is a bare button: no fill at rest,
/// the hover fill under the pointer, and a tint of its color while [selected](Self::selected). Its
/// ink is the muted ink at rest, `color` while on or under the pointer, and the disabled ink while
/// it [answers nothing](Self::disabled); the hover fill is the one a toolbar chip lifts to. Builder
/// chain ending in [`show`](Self::show), like a palantir
/// widget.
#[derive(Debug)]
pub(crate) struct IconButton {
    icon: Icon,
    wid: WidgetId,
    color: RgbaF32,
    tooltip: &'static str,
    kind: Kind,
    selected: bool,
    disabled: bool,
    visibility: Visibility,
    is_inline: bool,
}

impl IconButton {
    pub(crate) const fn press(
        icon: Icon,
        wid: WidgetId,
        color: RgbaF32,
        tooltip: &'static str,
    ) -> Self {
        Self {
            icon,
            wid,
            color,
            tooltip,
            kind: Kind::Press,
            selected: false,
            disabled: false,
            visibility: Visibility::Visible,
            is_inline: false,
        }
    }

    pub(crate) const fn mark(
        icon: Icon,
        wid: WidgetId,
        color: RgbaF32,
        tooltip: &'static str,
    ) -> Self {
        Self {
            icon,
            wid,
            color,
            tooltip,
            kind: Kind::Mark,
            selected: false,
            disabled: false,
            visibility: Visibility::Visible,
            is_inline: false,
        }
    }

    /// The button in a line of text, as in a tab, whose height it keeps.
    pub(crate) const fn inline(mut self) -> Self {
        self.is_inline = true;
        self
    }

    /// A hidden button keeps its place and answers nothing.
    pub(crate) const fn visibility(mut self, visibility: Visibility) -> Self {
        self.visibility = visibility;
        self
    }

    pub(crate) const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub(crate) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Record the button. A mark is never clicked.
    pub(crate) fn show(self, ui: &mut Recorder, theme: &Theme) -> Response {
        let Self {
            icon,
            wid,
            color,
            tooltip,
            kind,
            selected,
            disabled,
            visibility,
            is_inline,
        } = self;
        let fit = if is_inline {
            theme.icon.inline
        } else {
            theme.icon.control
        };
        let (inset, side) = (fit.inset, fit.icon);
        let (style, sense) = match kind {
            Kind::Press => (
                support::toggle_looks(theme, color, theme.radius.control),
                Sense::CLICK,
            ),
            Kind::Mark => (mark_style(theme, color), Sense::HOVER),
        };
        let button = Button::unlabeled()
            .id(wid)
            .visibility(visibility)
            .size(fit.side())
            .sense(sense)
            .focusable(false)
            .style(&style)
            .selected(selected)
            .disabled(disabled)
            .show_with(ui, |ui, text| {
                icon.draw(ui, Rect::new(inset, inset, side, side), text.color);
            });
        support::tooltip_after(ui, &button, Some(tooltip));
        button
    }
}

/// A mark's looks: `color` and no fill in every state.
fn mark_style(theme: &Theme, color: RgbaF32) -> ButtonTheme {
    let still = support::look(None, color, theme.radius.control);
    let looks = support::hover_looks(still.clone(), still);
    support::flush_button(looks.clone(), looks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use palantir::{ColorScheme, WidgetLook};

    fn fill(look: &WidgetLook) -> RgbaF32 {
        look.chrome.paint.fill.as_solid().expect("a solid fill")
    }

    /// An "on" button rests under the hover lift an "off" one takes, so "on" never reads as
    /// "hovered", and lifts past it under the pointer, so hovering it still shows. For the two
    /// inks a node's toggles take: the cache's and the disable's.
    #[test]
    fn an_on_button_rests_under_the_hover_lift_and_rises_past_it() {
        let theme = Theme::new(ColorScheme::Dark);
        let looks = |ink| support::toggle_looks(&theme, ink, theme.radius.control);
        let off = looks(theme.ink.muted);
        let lift = fill(&off.unselected.hovered);
        assert!(
            off.unselected.normal.chrome.paint.fill.is_noop(),
            "a resting button paints no quad"
        );
        for (ink, name) in [(theme.badge.cache, "cache"), (theme.ink.muted, "disable")] {
            let on = looks(ink).selected;
            assert!(
                fill(&on.normal).luminance() < lift.luminance(),
                "{name}: on reads as hovered"
            );
            assert!(
                fill(&on.hovered).luminance() > lift.luminance(),
                "{name}: hovering on does not show"
            );
        }
    }
}
