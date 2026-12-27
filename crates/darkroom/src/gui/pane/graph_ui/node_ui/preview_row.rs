//! A preview node's body content: the value wired into it.
//!
//! It stands between the port rows and the footer, whose last line is [`image_facts`]; selection,
//! dragging, the breaker and the input wire come from the node machinery.

use crate::gui::ui_action::{Ui, UiAction};
use palantir::{
    Align, Configure, CursorIcon, Fit, ImagePaint, Justify, Panel, Sense, Shape, SizeSpec, Sizing,
    Text, TextWrap, VAlign, fmt,
};

use crate::core::edit::document_request::DocumentRequest;
use crate::gui::format::bytes::Bytes;
use crate::gui::format::pixel_size::PixelSize;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::node_ui::card;
use crate::gui::pane::graph_ui::node_ui::card::LabeledValue;
use crate::gui::pane::graph_ui::node_ui::node_record::NodeRecord;
use crate::gui::pane::graph_ui::wid;
use crate::gui::state::preview_store::StoredContent;
use crate::gui::widgets::support;

/// Height of the value area itself, excluding the header, port row, and info footer. Fixed, so
/// a node does not resize as values arrive and vanish.
const PREVIEW_CONTENT_HEIGHT: f32 = 152.0;

/// What a preview shows when it has never received a value: a run that produced nothing and a
/// preview wired to nothing both mean "there is no value yet".
const EMPTY_LABEL: &str = "No value yet";

/// The value the node's program node published last, if the pane shows an instance that has one.
fn stored(node: NodeCtx<'_>) -> Option<&StoredContent> {
    let previews = node.graph_ctx.run_state().previews();
    previews.get(node.program_id()?)
}

/// Draws one preview node's value area.
pub(super) fn show(ui: &mut Ui, record: &NodeRecord<'_, '_>) {
    let node = record.node;
    let theme = node.theme();
    let stored = stored(node);
    let has_image = stored.and_then(StoredContent::image).is_some();
    // A picture reads at any zoom; the line that stands in for one is words.
    let words = record.stage.ctx.words();
    let content = Panel::vstack()
        .id(wid::preview_image(node.graph_ctx.graph(), node.node_id))
        .size((Sizing::FILL, Sizing::fixed(PREVIEW_CONTENT_HEIGHT)))
        // The header's and footer's inset, so the image's left edge lines up with the title.
        .padding(card::band_padding(theme))
        .child_align(Align::CENTER)
        .justify(Justify::Center)
        // Only an image opens a viewer, so only an image is clickable.
        .sense(if has_image { Sense::CLICK } else { Sense::NONE })
        .show(ui, |ui| {
            if let Some(image) = stored.and_then(StoredContent::image) {
                ui.add_shape(
                    Shape::rect(),
                    ImagePaint::new(image.preview.handle.clone()).fit(Fit::Contain),
                );
            } else {
                // `message` complements `image`: it covers a formatted non-image value and a value
                // that failed to prepare, in the body ink; `EMPTY_LABEL` covers having nothing, in
                // the muted ink every empty state takes.
                let (text, style) = match stored.and_then(StoredContent::message) {
                    Some(message) => (
                        fmt!(ui, "{message}"),
                        support::sized_text(ui, theme.font.caption),
                    ),
                    None => (
                        ui.intern(EMPTY_LABEL),
                        support::muted_text(ui, theme, theme.font.caption),
                    ),
                };
                Text::new(text)
                    .style(&style)
                    .visibility(words)
                    .text_wrap(TextWrap::Wrap)
                    .show(ui);
            }
        })
        .response;
    if content.hovered() {
        ui.request_cursor(CursorIcon::Pointer);
    }
    // The card's one action: show this node's value at full resolution in the viewer that follows
    // the active preview. Navigation, not a graph edit, as the pane arrangement is the dock's.
    if has_image {
        let program_id = node
            .program_id()
            .expect("an image is stored only under a program node");
        content.on_click(ui, move |_| {
            UiAction::Document(DocumentRequest::ShowPreview(program_id))
        });
    }
}

/// The image's facts, the footer's last line: resolution, pixel format and original source size.
/// The line stands empty with no image, so a value that comes or goes changes no node's height.
pub(super) fn image_facts(ui: &mut Ui, node: NodeCtx<'_>) {
    let theme = node.theme();
    let image = stored(node).and_then(StoredContent::image);
    let line = support::figure_text(ui, theme).block_height(1);
    Panel::hstack()
        .id_salt("preview_info")
        .size(SizeSpec::FILL_W)
        .min_size((0.0, line))
        .gap(theme.space.md)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            let Some(image) = image else {
                return;
            };
            card::bare_value(ui, theme, PixelSize(image.preview.native_size));
            card::bare_value(ui, theme, image.preview.native_format);
            Panel::hstack()
                .id_salt("preview_info_size")
                .size(SizeSpec::HUG)
                .gap(theme.space.xs)
                .child_align(VAlign::Center)
                .show(ui, |ui| {
                    LabeledValue {
                        label: "Source",
                        value: Bytes::new(image.source_bytes as u64),
                    }
                    .show(ui, theme);
                });
        });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lens::DisplayStretch;
    use scenarium::{GraphId, ProgramId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::preview_func;
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;
    use crate::gui::state::preview_store;

    /// A preview says how its last run went, as every node does, and the facts of its image under
    /// that; the card is as tall before the image as with it.
    #[test]
    fn a_preview_shows_its_status_and_keeps_its_height() {
        let mut fixture = DocumentFixture::default();
        let node = fixture.add(&preview_func::func(Arc::default()));
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let body = wid::body(GraphId::Main, node);
        let text = |h: &CanvasHarness| {
            h.ui.widgets(None)
                .into_iter()
                .find(|widget| widget.id == body)
                .expect("the body is listed")
                .text
        };
        assert!(text(&h).ends_with("Not run"), "{}", text(&h));
        let height = h.node_rect(node).size.h;

        h.ctx.run_state.previews_mut().publish(
            ProgramId::from(node),
            preview_store::test_internals::opaque_image_value(),
            DisplayStretch::Linear,
        );
        h.ctx.run_state.previews_mut().settle(&mut h.ui.assets());
        h.prime(2);
        // 2 × 1 RGB8 is 6 bytes.
        let facts = "Not run 2 \u{d7} 1 RGB u8 Source 6 B";
        assert!(text(&h).ends_with(facts), "{}", text(&h));
        assert_eq!(h.node_rect(node).size.h, height);
    }

    /// Clicking a preview card's image asks the dock for that node's viewer tab, the canvas's one
    /// view-tier request.
    #[test]
    fn clicking_a_preview_card_asks_for_its_viewer_tab() {
        let mut fixture = DocumentFixture::default();
        let node = fixture.add(&preview_func::func(Arc::default()));
        let mut h = CanvasHarness::new(fixture);
        // The run projection `App` would have filled from a completed run:
        // without a value the card records `Sense::NONE` and swallows the click.
        h.ctx.run_state.previews_mut().publish(
            ProgramId::from(node),
            preview_store::test_internals::opaque_image_value(),
            DisplayStretch::Linear,
        );
        h.ctx.run_state.previews_mut().settle(&mut h.ui.assets());
        h.prime(2);
        assert!(
            h.shown_previews.is_empty(),
            "nothing asked for before the click"
        );

        h.ui.click(wid::preview_image(GraphId::Main, node));
        let intents = h.frame();

        assert_eq!(h.shown_previews, [ProgramId::from(node)]);
        assert!(
            intents.is_empty(),
            "opening a viewer is navigation, not a graph edit: {intents:?}"
        );
    }
}
