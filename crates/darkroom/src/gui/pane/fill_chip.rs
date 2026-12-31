//! The chip that gives a pane the whole window, on the bar of each pane that can take it.

use palantir::WidgetId;

use crate::core::document::Document;
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::document_request::DocumentRequest;
use crate::gui::command::Command;
use crate::gui::theme::Theme;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::chip::{Chip, ChipFace};
use crate::gui::widgets::icon::Icon;

/// Record the chip of `tab`'s pane: Back, in a word, while the pane fills the window, as no tab strip
/// shows a way out then.
pub(crate) fn show(ui: &mut Ui, theme: &Theme, wid: WidgetId, document: &Document, tab: TabRef) {
    let chip = Chip::command(wid, Command::FillWindow);
    if document.filled() == Some(tab) {
        chip.word(ChipFace::IconAndWord, "Back")
            .show_icon(ui, theme, Icon::Shrink)
            .on_click(ui, |_| UiAction::Document(DocumentRequest::Fill(None)));
    } else {
        chip.show_icon(ui, theme, Icon::Expand)
            .on_click(ui, move |_| {
                UiAction::Document(DocumentRequest::Fill(Some(tab)))
            });
    }
}
