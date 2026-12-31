//! The pages over the window rather than beside the graph: the preferences and the keyboard page.

mod keyboard;
pub(crate) mod preferences;

use palantir::{
    Configure, Modal, Panel, Response, Scroll, Sizing, Spacing, Text, VAlign, WidgetId,
};

use crate::core::io::preferences::Preferences;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::sheet::Sheet;
use crate::gui::main_window::sheet::preferences::PreferencesForm;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::icon::Icon;
use crate::gui::widgets::icon_button::IconButton;
use crate::gui::widgets::support;

pub(crate) const MODAL_WID: WidgetId = WidgetId::named("darkroom.sheet");
pub(crate) const CLOSE_WID: WidgetId = WidgetId::named("darkroom.sheet.close");

/// The preferences' width, in logical px: a path field beside its Browse button, and no wider, so a
/// label and its control stay in one glance.
const PREFERENCES_WIDTH: f32 = 680.0;

/// Record `sheet` over the window: its title and the button that closes it over a page that scrolls
/// where the window is shorter. Esc and a press outside close it too.
pub(crate) fn show(ui: &mut Ui, theme: &Theme, sheet: Sheet, preferences: &Preferences) {
    let inset = theme.space.xl;
    let width = match sheet {
        Sheet::Preferences => Sizing::fixed(PREFERENCES_WIDTH),
        Sheet::Keyboard => Sizing::HUG,
    };
    Modal::new()
        .id(MODAL_WID)
        .width(width)
        .margin(inset)
        .padding(Spacing::ZERO)
        .show(ui, |ui| {
            Panel::hstack()
                .width(Sizing::FILL)
                .padding(Spacing::new(inset, inset, inset, theme.space.sm))
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    Text::new(sheet.label()).style(&theme.text.title).show(ui);
                    support::hspacer(ui);
                    close_button(ui, theme);
                });
            Scroll::vertical()
                .id_salt(("page", sheet))
                .width(Sizing::FILL)
                .show(ui, |ui| {
                    Panel::vstack()
                        .width(Sizing::FILL)
                        .padding(Spacing::new(inset, theme.space.sm, inset, inset))
                        .show(ui, |ui| match sheet {
                            Sheet::Preferences => PreferencesForm { theme }.show(ui, preferences),
                            Sheet::Keyboard => keyboard::show(ui, theme),
                        });
                });
        })
        .on_close(ui, |_| UiAction::App(AppCommand::Sheet(None)));
}

fn close_button(ui: &mut Ui, theme: &Theme) -> Response {
    IconButton::press(Icon::Cross, CLOSE_WID, theme.ink.text, "Close")
        .show(ui, theme)
        .on_click(ui, |_| UiAction::App(AppCommand::Sheet(None)))
}
