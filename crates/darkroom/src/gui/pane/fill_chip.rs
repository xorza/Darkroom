//! The chip that gives a pane the whole window, on the bar of each pane that can take it.

use palantir::WidgetId;

use crate::core::document::Document;
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::gui::command::Command;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::{Chip, ChipFace};
use crate::gui::widgets::icon::Icon;

/// Record the chip of `tab`'s pane: Back, in a word, while the pane fills the window, as no tab
/// strip shows a way out then. It fills its own pane, where the command picks one, so the command
/// gives it the words and the chord alone.
pub(crate) fn show(ui: &mut Ui, theme: &Theme, wid: WidgetId, document: &Document, tab: TabRef) {
    let command = Command::FillWindow;
    let chip = Chip::new(wid, command.spec().label).shortcut(command.keys());
    if document.workspace().filled() == Some(tab) {
        chip.word(ChipFace::IconAndWord, "Back")
            .show_icon(ui, theme, Icon::Shrink)
            .on_click(ui, |_| UiAction::navigate(Navigation::Fill(None)));
    } else {
        chip.show_icon(ui, theme, Icon::Expand)
            .on_click(ui, move |_| UiAction::navigate(Navigation::Fill(Some(tab))));
    }
}
